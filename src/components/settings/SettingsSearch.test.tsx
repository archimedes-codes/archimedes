import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { makeSettings } from "@/test/fixtures/settings";
import { resetStores } from "@/test/resetStores";
import { useSettings } from "@/store/settings";
import { useSettingsNavigation } from "@/store/settingsNavigation";
import { searchSettings } from "./settingsSearch";
import SettingsSidebar from "./SettingsSidebar";
import SettingsPage from "./SettingsPage";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("@/lib/tauri");
  return {
    ...actual,
    getSettings: vi.fn(),
    saveSettings: vi.fn().mockResolvedValue(undefined),
    listModels: vi.fn().mockResolvedValue([]),
    listProviderStatuses: vi.fn().mockResolvedValue({}),
    listTools: vi.fn().mockResolvedValue([]),
    listKnownProviders: vi.fn().mockResolvedValue([]),
    getProviderBudget: vi.fn().mockResolvedValue([]),
    shellSandboxAvailable: vi.fn().mockResolvedValue(false),
    listAgentDefinitionReports: vi.fn().mockResolvedValue([]),
    listSkills: vi.fn().mockResolvedValue([]),
    listSkillRemotes: vi.fn().mockResolvedValue([]),
  };
});

vi.mock("@/lib/version", () => ({
  getAppInfo: vi.fn().mockResolvedValue({ version: "0.0.0", platform: "linux" }),
}));

import { getSettings, listAgentDefinitionReports } from "@/lib/tauri";

describe("searchSettings (global Settings search engine)", () => {
  it("returns empty results for blank queries", () => {
    expect(
      searchSettings({
        query: "   ",
        settings: makeSettings(),
        agents: [],
        skills: [],
      }),
    ).toEqual([]);
  });

  it("finds both Settings and Agent overrides for 'thinking'", () => {
    const settings = makeSettings({
      agentOverrides: {
        researcher: { thinking: "high" },
        reviewer: { thinking: "medium" },
      },
    });
    const groups = searchSettings({
      query: "thinking",
      settings,
      agents: [],
      skills: [],
    });

    const settingsGroup = groups.find((g) => g.id === "settings");
    expect(settingsGroup?.results.map((r) => r.label)).toContain(
      "Default thinking level",
    );
    expect(settingsGroup?.results.map((r) => r.label)).toContain(
      "Default Chat thinking level",
    );

    const agentGroup = groups.find((g) => g.id === "agent-overrides");
    expect(agentGroup?.results).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          label: "researcher",
          meta: "High",
          target: expect.objectContaining({
            section: "agents",
            itemId: "researcher",
            controlId: "agents.thinking",
          }),
        }),
        expect.objectContaining({
          label: "reviewer",
          meta: "Medium",
          target: expect.objectContaining({
            section: "agents",
            itemId: "reviewer",
            controlId: "agents.thinking",
          }),
        }),
      ]),
    );
  });

  it("finds the auto-compact threshold and jumps to its General control", () => {
    const groups = searchSettings({
      query: "compaction threshold tokens",
      settings: makeSettings(),
      agents: [],
      skills: [],
    });
    expect(groups.find((g) => g.id === "settings")?.results).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          label: "Auto-compact threshold",
          target: expect.objectContaining({
            section: "general",
            controlId: "general.autoCompactThresholdTokens",
          }),
        }),
      ]),
    );
  });

  it("surfaces providers, external harnesses (with Auto-approve warning), MCP servers, and skills", () => {
    const settings = makeSettings({
      providers: [
        {
          id: "litellm",
          name: "RIP Tokens!",
          baseUrl: "https://proxy.example/v1",
          apiKey: "k",
          api: "litellm",
        },
      ],
      externalHarnesses: [
        {
          id: "antigravity",
          name: "Antigravity",
          command: "agy",
          args: ["acp"],
          env: {},
          enabled: true,
          autoApprove: true,
          models: [],
        },
      ],
      mcpServers: {
        github: { url: "https://mcp.github.example" },
      },
    });

    const connGroups = searchSettings({
      query: "antigravity",
      settings,
      agents: [],
      skills: [],
    });
    expect(connGroups.find((g) => g.id === "connections")?.results[0]).toEqual(
      expect.objectContaining({
        label: "Antigravity",
        meta: "Auto-approve on",
        target: { section: "models", itemId: "harness:antigravity" },
      }),
    );

    const mcpGroups = searchSettings({
      query: "github",
      settings,
      agents: [],
      skills: [],
    });
    expect(mcpGroups.find((g) => g.id === "mcp")?.results[0]).toEqual(
      expect.objectContaining({
        label: "github",
        meta: "HTTP",
        target: {
          section: "mcp",
          itemId: "github",
          controlId: "mcp.server.github",
        },
      }),
    );

    const skillGroups = searchSettings({
      query: "backlog",
      settings,
      agents: [],
      skills: [
        {
          name: "add-idea-to-backlog",
          description: "Record an idea on the board",
          path: "/home/u/.agents/skills/add-idea-to-backlog/SKILL.md",
          dir: "/home/u/.agents/skills/add-idea-to-backlog",
          scope: "user",
          body: "",
          disableModelInvocation: false,
          shadowed: [],
        },
      ],
    });
    expect(skillGroups.find((g) => g.id === "skills")?.results[0]).toEqual(
      expect.objectContaining({
        label: "add-idea-to-backlog",
        meta: "Global",
        target: { section: "skills", itemId: "add-idea-to-backlog" },
      }),
    );
  });

  it("filters Linux-only compatibility settings by platform", () => {
    const onMac = searchSettings({
      query: "wayland",
      settings: makeSettings(),
      agents: [],
      skills: [],
      platform: "macos",
    });
    expect(onMac).toEqual([]);

    const onLinux = searchSettings({
      query: "wayland",
      settings: makeSettings(),
      agents: [],
      skills: [],
      platform: "linux",
    });
    expect(onLinux[0]?.results[0]).toEqual(
      expect.objectContaining({
        label: "Display backend",
        target: expect.objectContaining({
          section: "startup",
          controlId: "startup.linuxDisplayBackend",
        }),
      }),
    );
  });

  it("omits controlId for pure section-level entries so jumps do not leave an unconsumed target", () => {
    const groups = searchSettings({
      query: "git sources",
      settings: makeSettings(),
      agents: [],
      skills: [],
    });
    const result = groups.find((g) => g.id === "settings")?.results.find(
      (r) => r.label === "Git sources",
    );
    expect(result?.target).toEqual({ section: "sources", reveal: undefined });
    expect(result?.target.controlId).toBeUndefined();
  });
});

describe("Settings navigation & search regressions", () => {
  beforeEach(() => {
    resetStores();
    vi.clearAllMocks();
    useSettingsNavigation.setState({ searchQuery: "", focusTarget: null });
  });

  afterEach(() => {
    cleanup();
    useSettingsNavigation.setState({ searchQuery: "", focusTarget: null });
  });

  it("navigates to a connection via jumpTo without trapping the user when switching sections", async () => {
    const settings = makeSettings({
      providers: [
        {
          id: "tama",
          name: "Tama",
          baseUrl: "https://tama.example/v1",
          apiKey: "secret",
          api: "openai-completions",
        },
      ],
    });
    vi.mocked(getSettings).mockResolvedValue(settings);
    useSettings.setState({ settings, loaded: true });

    render(<SettingsPage onReturnToWorkspace={vi.fn()} />);

    // Jump to provider:tama (no controlId).
    act(() => {
      useSettingsNavigation.getState().jumpTo({
        section: "models",
        itemId: "provider:tama",
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId("provider-editor-tama")).toBeTruthy();
    });

    // Focus target was consumed and cleared.
    expect(useSettingsNavigation.getState().focusTarget).toBeNull();

    // Clicking another section stays on that section without snapping back.
    fireEvent.click(screen.getByRole("button", { name: "Appearance" }));
    await waitFor(() => {
      expect(
        screen.getByRole("heading", { level: 1, name: "Appearance" }),
      ).toBeTruthy();
    });
    expect(
      screen.getByRole("button", { name: "Appearance" }).getAttribute("aria-current"),
    ).toBe("page");
  });

  it("exposes combobox/listbox ARIA semantics, clamps activeIndex when results shrink, and scrolls active option into view", () => {
    const originalDescriptor = Object.getOwnPropertyDescriptor(
      Element.prototype,
      "scrollIntoView",
    );
    const scrollSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollSpy;
    try {
      const twoProviders = makeSettings({
        providers: [
          {
            id: "alpha",
            name: "Alpha Proxy",
            baseUrl: "https://alpha.example/v1",
            apiKey: "k1",
            api: "openai-completions",
          },
          {
            id: "beta",
            name: "Beta Proxy",
            baseUrl: "https://beta.example/v1",
            apiKey: "k2",
            api: "openai-completions",
          },
        ],
      });
      useSettings.setState({ settings: twoProviders, loaded: true });

      render(
        <SettingsSidebar
          section="general"
          onSelectSection={vi.fn()}
          platform="linux"
        />,
      );

      const input = screen.getByRole("combobox", { name: "Search settings" });
      expect(input.getAttribute("aria-expanded")).toBe("false");
      expect(input.getAttribute("aria-controls")).toBe("settings-search-results");

      fireEvent.change(input, { target: { value: "proxy" } });
      expect(input.getAttribute("aria-expanded")).toBe("true");
      expect(screen.getByRole("listbox")).toBeTruthy();

      const options = screen.getAllByRole("option");
      expect(options.length).toBeGreaterThanOrEqual(3);
      expect(options[0]!.getAttribute("aria-selected")).toBe("true");
      expect(input.getAttribute("aria-activedescendant")).toBe(options[0]!.id);

      // Move to the last option, then shrink results without changing the query.
      const lastIdx = options.length - 1;
      for (let i = 0; i < lastIdx; i++) {
        fireEvent.keyDown(input, { key: "ArrowDown" });
      }
      expect(options[lastIdx]!.getAttribute("aria-selected")).toBe("true");
      expect(input.getAttribute("aria-activedescendant")).toBe(options[lastIdx]!.id);
      expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest" });

      act(() => {
        useSettings.setState({
          settings: makeSettings({ providers: [] }),
          loaded: true,
        });
      });

      const shrunkOptions = screen.getAllByRole("option");
      expect(shrunkOptions.length).toBeLessThan(options.length);
      const clampedLast = shrunkOptions[shrunkOptions.length - 1]!;
      expect(clampedLast.getAttribute("aria-selected")).toBe("true");
      expect(input.getAttribute("aria-activedescendant")).toBe(clampedLast.id);
    } finally {
      if (originalDescriptor) {
        Object.defineProperty(
          Element.prototype,
          "scrollIntoView",
          originalDescriptor,
        );
      } else {
        delete (Element.prototype as Partial<Element>).scrollIntoView;
      }
    }
  });

  it("loads full agent reports in SettingsSidebar so file-defined model, thinking, and permissions are searchable", async () => {
    vi.mocked(listAgentDefinitionReports).mockResolvedValue([
      {
        name: "auditor",
        description: "Checks invariants",
        scope: "space",
        path: "/repo/.agents/auditor.md",
        file: {
          model: "anthropic/claude-opus-4",
          thinking: "high",
          tools: ["read"],
          permission: null,
        },
        override: { model: null, thinking: null, tools: null, permission: null },
        effective: {
          model: "anthropic/claude-opus-4",
          thinking: "high",
          tools: ["read"],
          permission: null,
        },
        source: {
          model: "file",
          thinking: "file",
          tools: "file",
          permission: "parent",
        },
        toolsRefused: [],
        filePermission: {
          tools: [
            [
              "bash",
              {
                patterns: [{ pattern: "*", action: "deny" }],
                whole_tool: true,
              },
            ],
          ],
        },
        frontmatterNotes: [],
        shadowed: [],
      },
    ]);
    useSettings.setState({ settings: makeSettings(), loaded: true });
    const onSelectSection = vi.fn();

    render(
      <SettingsSidebar
        section="general"
        onSelectSection={onSelectSection}
        platform="linux"
      />,
    );

    const input = screen.getByRole("combobox", { name: "Search settings" });

    // Match by file-defined model (absent from name and description).
    fireEvent.change(input, { target: { value: "claude-opus-4" } });
    await waitFor(() => {
      expect(screen.getByRole("option", { name: /auditor/i })).toBeTruthy();
    });

    // Match by file-defined thinking level.
    fireEvent.change(input, { target: { value: "high" } });
    await waitFor(() => {
      expect(screen.getByRole("option", { name: /auditor/i })).toBeTruthy();
    });

    // Match by file-defined permissions and jump with reveal="file-permissions".
    fireEvent.change(input, { target: { value: "file permissions" } });
    const permOption = await waitFor(() =>
      screen.getByRole("option", { name: /auditor/i }),
    );
    fireEvent.click(permOption);

    expect(onSelectSection).toHaveBeenCalledWith("agents");
    expect(useSettingsNavigation.getState().focusTarget).toEqual(
      expect.objectContaining({
        section: "agents",
        itemId: "auditor",
        reveal: "file-permissions",
      }),
    );
  });
});
