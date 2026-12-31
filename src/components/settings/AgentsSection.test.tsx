import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type {
  AgentDefinitionReportDto,
  AgentFrontmatterNote,
  AppSettings,
  ModelDto,
} from "@/lib/tauri";
import { useSessions } from "@/store/sessions";
import { useSettingsNavigation } from "@/store/settingsNavigation";
import AgentsSection from "./AgentsSection";

const mockUseAgentCatalog = vi.fn<() => AgentDefinitionReportDto[]>(() => []);
const mockClearAgentCatalogCache = vi.fn();
const mockPatchAgentOverrides = vi.fn(() => Promise.resolve());
let mockRolledBackWrites = 0;

vi.mock("@/hooks/useAgentCatalog", () => ({
  useAgentCatalog: () => mockUseAgentCatalog(),
  clearAgentCatalogCache: () => mockClearAgentCatalogCache(),
}));

vi.mock("@/hooks/useAgentOverridesWrites", () => ({
  useAgentOverridesWrites: () => ({
    settings: null,
    rolledBackWrites: mockRolledBackWrites,
    patchAgentOverrides: mockPatchAgentOverrides,
  }),
}));

function agentRow(
  overrides: Partial<AgentDefinitionReportDto> = {},
): AgentDefinitionReportDto {
  return {
    name: "explore",
    description: "Fast local codebase lookup.",
    scope: "user",
    path: "/home/u/.agents/explore.md",
    file: { model: null, thinking: null, tools: ["read", "grep"], permission: null },
    override: { model: null, thinking: null, tools: null, permission: null },
    effective: { model: null, thinking: null, tools: ["read", "grep"], permission: null },
    source: {
      model: "parent",
      thinking: "parent",
      tools: "file",
      permission: "parent",
    },
    toolsRefused: [],
    filePermission: null,
    frontmatterNotes: [],
    shadowed: [],
    ...overrides,
  };
}

function settingsWith(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    theme: "dark",
    palette: null,
    paneLayout: {},
    defaultTrustNewSpaces: false,
    defaultModel: null,
    defaultThinkingLevel: null,
    enabledTools: [],
    providers: [{ id: "anthropic", name: "Anthropic" }],
    mcpServers: {},
    agentOverrides: {},
    font: { sizePx: 14, uiFamily: null, codeFamily: null },
    spinnerStyle: null,
    emptyStateAnimation: null,
    ...overrides,
  } as unknown as AppSettings;
}

const MODELS: ModelDto[] = [
  {
    id: "claude-sonnet-4",
    provider: "anthropic",
    displayName: "Claude Sonnet 4",
    selectable: true,
    supportsTools: true,
    thinkingLevels: ["none", "low", "medium", "high"],
  } as unknown as ModelDto,
];

beforeEach(() => {
  mockUseAgentCatalog.mockReset();
  mockPatchAgentOverrides.mockReset();
  mockRolledBackWrites = 0;
  useSessions.setState({ activeSpacePath: "/repo" });
});

afterEach(() => {
  cleanup();
});

describe("AgentsSection", () => {
  it("renders agent cards with scope pills, keeps tools collapsed by default, and toggles tool chips on Customize", () => {
    mockUseAgentCatalog.mockReturnValue([
      agentRow({ name: "explore", scope: "user" }),
      agentRow({
        name: "reviewer",
        scope: "space",
        path: "/repo/.agents/reviewer.md",
        description: "Reviews pull requests.",
      }),
    ]);

    render(
      <AgentsSection
        settings={settingsWith()}
        models={MODELS}
        tools={["read", "grep", "bash"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    const exploreCard = document.querySelector(
      '[data-agent-card="explore"]',
    ) as HTMLElement;
    expect(within(exploreCard).getAllByText("Global").length).toBeGreaterThan(0);
    expect(within(exploreCard).getByText("Fast local codebase lookup.")).toBeTruthy();
    // Tools picker starts collapsed (no tool chips rendered until expanded).
    expect(
      within(exploreCard).queryByRole("checkbox", {
        name: "Override tool bash for explore",
      }),
    ).toBeNull();

    // Expand tools and toggle `bash`.
    fireEvent.click(
      within(exploreCard).getByRole("button", {
        name: "Customize tools for explore",
      }),
    );
    const bashChip = within(exploreCard).getByRole("checkbox", {
      name: "Override tool bash for explore",
    });
    expect(bashChip.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(bashChip);
    expect(mockPatchAgentOverrides).toHaveBeenCalledWith({
      explore: { tools: ["bash"] },
    });
  });

  it("filters cards by search query and resets overrides with the Reset button", () => {
    mockUseAgentCatalog.mockReturnValue([
      agentRow({ name: "explore" }),
      agentRow({
        name: "general",
        path: "/home/u/.agents/general.md",
        description: "General implementation agent.",
      }),
    ]);

    render(
      <AgentsSection
        settings={settingsWith({
          agentOverrides: {
            explore: { model: "anthropic/claude-sonnet-4", thinking: "medium" },
            general: { thinking: "high" },
          },
        })}
        models={MODELS}
        tools={["read", "bash"]}
        thinkingLevelUnion={["none", "medium", "high"]}
      />,
    );

    fireEvent.change(screen.getByRole("searchbox", { name: "Search agents" }), {
      target: { value: "exp" },
    });
    expect(document.querySelector('[data-agent-card="explore"]')).toBeTruthy();
    expect(document.querySelector('[data-agent-card="general"]')).toBeNull();

    fireEvent.click(
      screen.getByRole("button", { name: "Reset explore overrides" }),
    );
    expect(mockPatchAgentOverrides).toHaveBeenCalledWith({
      general: { thinking: "high" },
    });
  });

  it("hides frontmatter notes behind a collapsible disclosure and exposes stale overrides when a Space is open", () => {
    mockUseAgentCatalog.mockReturnValue([
      agentRow({
        name: "explore",
        frontmatterNotes: [{ unknownKey: "mode" }],
      }),
    ]);

    render(
      <AgentsSection
        settings={settingsWith({
          agentOverrides: { ghost: { thinking: "low" } },
        })}
        models={MODELS}
        tools={["read"]}
        thinkingLevelUnion={["low"]}
      />,
    );

    expect(screen.queryByText(/Unknown frontmatter key: mode/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /File notes \(1\)/ }));
    expect(screen.getByText("Unknown frontmatter key: mode")).toBeTruthy();

    // Stale override is removable.
    expect(screen.getByText("ghost")).toBeTruthy();
    fireEvent.click(
      screen.getByRole("button", { name: "Remove ghost override" }),
    );
    expect(mockPatchAgentOverrides).toHaveBeenCalledWith({});
  });

  it("announces every describeNote reason, in the file's order, as its own sentence", () => {
    // `describeNote` in `src/components/settings/AgentCard.tsx` is the only
    // user-visible announcement of WHY a definition's frontmatter was not
    // honoured IN SETTINGS, and this is the file that renders it (`AgentCard` has
    // exactly one importer, `AgentsSection.tsx`). The other renderer is
    // `src/components/agents/PermissionReport.tsx`, reached from the Agents
    // dialog, and its sentences are pinned separately: `AgentsDialog.test.tsx`
    // asserts six of its seven arms through `note("unrecognizedToolKey", …)` and
    // friends, but `grep -c 'describeNote'` in that file is 0 — no test names the
    // symbol, so its fall-through sentence stays unpinned here too. ADR 0136's
    // *Honest limits* recorded the `PathPatternRules` mislabel that ADR 0144 then
    // ruled on, and it is ADR 0144's opening line that says card #75 DISCHARGES
    // that deferral, not a *Honest limits* bullet naming the rest as open. Seven
    // inline literals, one per arm, in the order `describeNote` tests them.
    //
    // NO `note(kind, value: string)` HELPER. That signature is real, but its home
    // is `note` at `src/components/AgentsDialog.test.tsx:110`, and it is cited by
    // `docs/decisions/0144-*.md` for a weakness rather than located there as a
    // pin: it builds `{[kind]: value}` behind an `as` cast, so a Rust-side rename
    // or a new variant passes straight through it — the exact weakness this pin
    // exists to close. The literals are spelled out, each one the serialised wire
    // element, so the renderer's tagged key is what the compiler and this test
    // both read.
    mockUseAgentCatalog.mockReturnValue([
      agentRow({
        name: "explore",
        // `shadowed` STAYS EMPTY (the `agentRow` default): the disclosure label is
        // a THREE-WAY ternary (`notes.length > 0 && shadowed.length > 0` /
        // `notes.length > 0` / else), so one shadowed loser would make the label
        // `7 file notes · 1 shadowed` and the regex below would no longer be
        // matching the WHOLE label.
        shadowed: [],
        frontmatterNotes: [
          // 1. the `unknownKey` `in`-guard arm.
          { unknownKey: "mode" },
          // 2. the `unrecognizedToolKey` arm, verbatim tool name.
          { unrecognizedToolKey: "grep_all" },
          // 3-5. the three variants of the nested ternary inside the
          // `unsupportedUnvalidatedMatcher` arm.
          { unsupportedUnvalidatedMatcher: "bashPatternRules" },
          { unsupportedUnvalidatedMatcher: "pathPatternRules" },
          {
            unsupportedUnvalidatedMatcher: "nonPathToolPatternRules",
          },
          // 6. the ternary's fall-through: a variant nobody has phrased yet, which
          // is why the arm exists. It does not type-check UNLESS cast, because
          // `AgentUnsupportedReason` is the CLOSED union the Rust enum is mirrored
          // by, and the mirror in `src/lib/tauri/types.ts` is a hand-copy with no
          // parity test. ONE cast on ONE literal in a test fixture is not the
          // drift this pin exists to catch (a silent wrong sentence is), and it is
          // why the sentence below is pinned rather than guessed.
          //
          // WHAT THE CAST COSTS, OWNED. The THREE literals above it are written
          // plainly, so `tsc` holds each one's tag and value to
          // `AgentUnsupportedReason` AS IT STANDS TODAY: a member they spell
          // being RENAMED or REMOVED reddens at that literal (measured,
          // `TS2820`) — what it does NOT do is redden on an ADDED member, since
          // widening the union cannot contradict a member already in it. And the
          // `as unknown as` below erases the check at BOTH ends, so that same
          // added member lands silently: the fixture keeps compiling and the arm
          // quietly serves its fall-through sentence. A new Rust variant is
          // therefore announced here by a failing expectation and nowhere else in
          // this file — this cast buys the pin its only unphraseable arm, and it
          // is the one place the mirror's drift is not compile-visible.
          {
            unsupportedUnvalidatedMatcher: "futureReasonClass",
          } as unknown as AgentFrontmatterNote,
          // 7. the fall-through `return`: any note that names no known key.
          { unknownAction: "maybe" },
        ],
      }),
    ]);

    render(
      <AgentsSection
        settings={settingsWith()}
        models={MODELS}
        tools={["read"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /File notes \(7\)/ }));

    const notesBlock = screen
      .getByRole("button", { name: /File notes \(7\)/ })
      .parentElement as HTMLElement;
    const captions = Array.from(notesBlock.querySelectorAll("li")).map(
      (item) => item.textContent,
    );

    expect(captions).toEqual([
      "Unknown frontmatter key: mode",
      "Unrecognised tool key: grep_all",
      "Bash pattern rules are parsed but not enforced",
      "Path pattern rules are parsed but not enforced",
      "Pattern rules are parsed but not enforced — this tool takes no path",
      "Unsupported matcher: futureReasonClass",
      "Unknown permission action: maybe",
    ]);
  });

  it("displays last-fetch resolved values and source labels for Model, Thinking, and Tools", () => {
    mockUseAgentCatalog.mockReturnValue([
      agentRow({
        name: "explore",
        override: {
          model: "anthropic/claude-sonnet-4",
          thinking: null,
          tools: null,
          permission: null,
        },
        file: {
          model: "openai/gpt-5",
          thinking: "low",
          tools: null,
          permission: null,
        },
        effective: {
          model: "anthropic/claude-sonnet-4",
          thinking: "low",
          tools: null,
          permission: null,
        },
        source: {
          model: "override",
          thinking: "file",
          tools: "parent",
          permission: "parent",
        },
      }),
    ]);

    render(
      <AgentsSection
        settings={settingsWith({
          agentOverrides: { explore: { model: "anthropic/claude-sonnet-4" } },
        })}
        models={MODELS}
        tools={["read", "grep"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    const card = document.querySelector(
      '[data-agent-card="explore"]',
    ) as HTMLElement;
    const modelResolved = card.querySelector(
      '[data-field-resolved="model"]',
    ) as HTMLElement;
    expect(modelResolved.textContent).toContain(
      "runs anthropic/claude-sonnet-4",
    );
    expect(within(modelResolved).getByText("override")).toBeTruthy();

    const thinkingResolved = card.querySelector(
      '[data-field-resolved="thinking"]',
    ) as HTMLElement;
    expect(thinkingResolved.textContent).toContain("runs low");
    expect(within(thinkingResolved).getByText("file")).toBeTruthy();

    const toolsResolved = card.querySelector(
      '[data-field-resolved="tools"]',
    ) as HTMLElement;
    expect(toolsResolved.textContent).toContain("runs —");
    expect(within(toolsResolved).getByText("Inherits parent tools")).toBeTruthy();
  });

  it("preserves toolsRefusedLabel ahead of runs when every named tool is disabled in Settings", () => {
    mockUseAgentCatalog.mockReturnValue([
      agentRow({
        name: "explore",
        file: { model: null, thinking: null, tools: ["grep"], permission: null },
        effective: { model: null, thinking: null, tools: [], permission: null },
        source: {
          model: "parent",
          thinking: "parent",
          tools: "file",
          permission: "parent",
        },
        toolsRefused: ["grep"],
      }),
    ]);

    render(
      <AgentsSection
        settings={settingsWith({ enabledTools: ["read"] })}
        models={MODELS}
        tools={["read", "grep"]}
        thinkingLevelUnion={["none", "low"]}
      />,
    );

    const card = document.querySelector(
      '[data-agent-card="explore"]',
    ) as HTMLElement;
    expect(
      within(card).getByText(
        "runs nothing — every tool it named is disabled in Settings: grep",
      ),
    ).toBeTruthy();
    expect(card.querySelector('[data-field-resolved="tools"]')).toBeNull();
  });

  it("discloses stored-pin mismatch, suppresses it after a local edit, and re-surfaces it when rolledBackWrites bumps", () => {
    const mismatchRow = agentRow({
      name: "explore",
      override: {
        model: "openai/gpt-5",
        thinking: null,
        tools: ["read"],
        permission: null,
      },
      effective: {
        model: "openai/gpt-5",
        thinking: null,
        tools: ["read"],
        permission: null,
      },
      source: {
        model: "override",
        thinking: "parent",
        tools: "override",
        permission: "parent",
      },
    });
    mockUseAgentCatalog.mockReturnValue([mismatchRow]);

    const { rerender } = render(
      <AgentsSection
        settings={settingsWith({
          agentOverrides: {
            explore: { model: "anthropic/claude-sonnet-4", tools: ["read"] },
          },
        })}
        models={MODELS}
        tools={["read", "grep"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    const cue = screen.getByTestId("agent-stored-pin-diff");
    expect(cue.textContent).toBe(
      "stored pin the last fetch saw differs — model openai/gpt-5",
    );
    expect(cue.closest("button")).toBeNull();
    expect(cue.closest('[role="button"]')).toBeNull();

    // Edit tools locally; tools now differs from last-fetch row.override.tools
    // ("read" vs "read, grep") but is suppressed because this mount caused it.
    fireEvent.click(
      screen.getByRole("button", { name: "Customize tools for explore" }),
    );
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Override tool grep for explore" }),
    );
    rerender(
      <AgentsSection
        settings={settingsWith({
          agentOverrides: {
            explore: {
              model: "anthropic/claude-sonnet-4",
              tools: ["read", "grep"],
            },
          },
        })}
        models={MODELS}
        tools={["read", "grep"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    // Model still differs (unexplained), tools is suppressed (local edit).
    expect(screen.getByTestId("agent-stored-pin-diff").textContent).toBe(
      "stored pin the last fetch saw differs — model openai/gpt-5",
    );

    // A failed save bumps rolledBackWrites, clearing suppression so tools
    // re-surfaces alongside model.
    mockRolledBackWrites = 1;
    rerender(
      <AgentsSection
        settings={settingsWith({
          agentOverrides: {
            explore: {
              model: "anthropic/claude-sonnet-4",
              tools: ["read", "grep"],
            },
          },
        })}
        models={MODELS}
        tools={["read", "grep"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    expect(screen.getByTestId("agent-stored-pin-diff").textContent).toBe(
      "stored pin the last fetch saw differs — model openai/gpt-5, tools read",
    );
  });

  it("shows no stored-pin mismatch cue when row.override agrees with stored settings", () => {
    mockUseAgentCatalog.mockReturnValue([
      agentRow({
        name: "explore",
        override: {
          model: "anthropic/claude-sonnet-4",
          thinking: "high",
          tools: null,
          permission: null,
        },
        effective: {
          model: "anthropic/claude-sonnet-4",
          thinking: "high",
          tools: ["read", "grep"],
          permission: null,
        },
        source: {
          model: "override",
          thinking: "override",
          tools: "file",
          permission: "parent",
        },
      }),
    ]);

    render(
      <AgentsSection
        settings={settingsWith({
          agentOverrides: {
            explore: { model: "anthropic/claude-sonnet-4", thinking: "high" },
          },
        })}
        models={MODELS}
        tools={["read", "grep"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    expect(screen.queryByTestId("agent-stored-pin-diff")).toBeNull();
  });

  it("keeps the inline tools drawer open after clearFocusTarget clears reveal='tools'", () => {
    mockUseAgentCatalog.mockReturnValue([agentRow({ name: "explore" })]);
    useSettingsNavigation.setState({ focusTarget: null });

    render(
      <AgentsSection
        settings={settingsWith()}
        models={MODELS}
        tools={["read", "grep", "bash"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    act(() => {
      useSettingsNavigation.getState().jumpTo({
        section: "agents",
        itemId: "explore",
        controlId: "agents.tools",
        reveal: "tools",
      });
    });

    expect(
      screen.getByRole("checkbox", { name: "Override tool bash for explore" }),
    ).toBeTruthy();

    // Clearing focusTarget (as happens after the 1.8s highlight timer) must NOT slam tools shut.
    act(() => {
      useSettingsNavigation.getState().clearFocusTarget();
    });

    expect(
      screen.getByRole("checkbox", { name: "Override tool bash for explore" }),
    ).toBeTruthy();
  });

  it("reopens the tools drawer and disclosures when repeating the same search jump after closing them", () => {
    mockUseAgentCatalog.mockReturnValue([
      agentRow({
        name: "explore",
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
      }),
    ]);
    useSettingsNavigation.setState({ focusTarget: null });

    render(
      <AgentsSection
        settings={settingsWith()}
        models={MODELS}
        tools={["read", "grep", "bash"]}
        thinkingLevelUnion={["none", "low", "medium", "high"]}
      />,
    );

    // First jump to tools opens the drawer.
    act(() => {
      useSettingsNavigation.getState().jumpTo({
        section: "agents",
        itemId: "explore",
        controlId: "agents.tools",
        reveal: "tools",
      });
    });
    expect(
      screen.getByRole("checkbox", { name: "Override tool bash for explore" }),
    ).toBeTruthy();

    // User closes the drawer via Done.
    fireEvent.click(
      screen.getByRole("button", { name: "Customize tools for explore" }),
    );
    expect(
      screen.queryByRole("checkbox", { name: "Override tool bash for explore" }),
    ).toBeNull();

    // Repeating the same search jump (new token) reopens the drawer.
    act(() => {
      useSettingsNavigation.getState().jumpTo({
        section: "agents",
        itemId: "explore",
        controlId: "agents.tools",
        reveal: "tools",
      });
    });
    expect(
      screen.getByRole("checkbox", { name: "Override tool bash for explore" }),
    ).toBeTruthy();

    // Same for File permissions disclosure: open -> close -> repeat jump -> reopens.
    act(() => {
      useSettingsNavigation.getState().jumpTo({
        section: "agents",
        itemId: "explore",
        reveal: "file-permissions",
      });
    });
    expect(screen.getByText("deny")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /File permissions/ }));
    expect(screen.queryByText("deny")).toBeNull();

    act(() => {
      useSettingsNavigation.getState().jumpTo({
        section: "agents",
        itemId: "explore",
        reveal: "file-permissions",
      });
    });
    expect(screen.getByText("deny")).toBeTruthy();
  });
});
