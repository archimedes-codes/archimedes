import { describe, expect, it, vi, beforeAll, afterEach } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import ProviderSection from "./ProviderSection";
import type { AppSettings, KnownProvider, ModelDto } from "@/lib/tauri";

// The Models section's own surface, rendered in isolation. Every piece of state
// lives in `SettingsPage`; these cases pin what `ProviderSection` does with the
// props it is handed. The page-level flows (the save document, the rename
// remap, the budget ledger) stay in `SettingsPage.test.tsx`.

vi.mock("../../lib/tauri", async () => {
  const actual =
    await vi.importActual<Record<string, unknown>>("../../lib/tauri");
  return { ...actual, externalOpen: vi.fn() };
});

beforeAll(() => {
  Element.prototype.scrollIntoView = vi.fn();
  Element.prototype.hasPointerCapture = vi.fn(() => false);
  Element.prototype.setPointerCapture = vi.fn();
  Element.prototype.releasePointerCapture = vi.fn();
  vi.stubGlobal("matchMedia", (q: string) => ({
    matches: false,
    media: q,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    addListener: vi.fn(),
    removeListener: vi.fn(),
    dispatchEvent: vi.fn(),
  }));
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const tamaProvider = {
  id: "tama",
  name: "Tama",
  baseUrl: "https://tama.wizards.town/v1",
  apiKey: "k",
  api: "openai-completions" as const,
  keyUrl: null,
};

/** A full document. Only `providers` and the Model-defaults fields vary here. */
function settingsWith(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    theme: "dark",
    palette: null,
    paneLayout: {},
    defaultTrustNewSpaces: false,
    defaultModel: null,
    defaultThinkingLevel: null,
    enabledTools: [],
    providers: [tamaProvider],
    mcpServers: {},
    font: { sizePx: 14, uiFamily: null, codeFamily: null },
    defaultThinkingLevels: {},
    agentOverrides: {},
    spinnerStyle: null,
    emptyStateAnimation: null,
    filePolicy: { reads: "allow", writes: "allow", shell: "allow" },
    web: {
      braveApiKey: "",
      tavilyApiKey: "",
      perplexityApiKey: "",
      keenableApiKey: "",
      searxngUrl: "",
      defaultProvider: "auto",
      proxy: "",
    },
    mcpMentionsEnabled: false,
    sessionNamingEnabled: true,
    sessionNamingModel: null,
    sessionNamingReasoning: null,
    attentionAlertsEnabled: true,
    attentionAlertDelaySecs: 15,
    attentionAlertSound: "pop",
    mailModeEnabled: true,
    primaryMode: "spaces",
    ...overrides,
  } as AppSettings;
}

/** The known-providers catalog: the 8 featured templates plus two extras. */
const KNOWN: KnownProvider[] = [
  { id: "openai", name: "OpenAI", baseUrl: "https://api.openai.com/v1", api: "openai-responses", keyUrl: "https://platform.openai.com/api-keys" },
  { id: "anthropic", name: "Anthropic", baseUrl: "https://api.anthropic.com/v1", api: "anthropic-messages", keyUrl: "https://console.anthropic.com/settings/keys" },
  { id: "xai", name: "xAI", baseUrl: "https://api.x.ai/v1", api: "openai-responses", keyUrl: "https://console.x.ai" },
  { id: "openrouter", name: "OpenRouter", baseUrl: "https://openrouter.ai/api", api: "anthropic-messages", keyUrl: "https://openrouter.ai/keys" },
  { id: "deepseek", name: "DeepSeek", baseUrl: "https://api.deepseek.com/anthropic", api: "anthropic-messages", keyUrl: "https://platform.deepseek.com/api_keys" },
  { id: "kimi", name: "Kimi", baseUrl: "https://api.moonshot.cn/anthropic", api: "anthropic-messages", keyUrl: "https://platform.kimi.com/console/api-keys" },
  { id: "minimax", name: "MiniMax", baseUrl: "https://api.minimaxi.com/anthropic", api: "anthropic-messages", keyUrl: "https://platform.minimaxi.com/console/access?tab=api-keys" },
  { id: "zai", name: "Z.ai", baseUrl: "https://api.z.ai/api/anthropic", api: "anthropic-messages", keyUrl: "https://z.ai/manage-apikey/apikey-list" },
  { id: "zai-api", name: "Z.ai API", baseUrl: "https://api.z.ai/api/paas/v4", api: "openai-completions", keyUrl: "https://z.ai/manage-apikey/apikey-list" },
  { id: "bigmodel", name: "BigModel", baseUrl: "https://open.bigmodel.cn/api/anthropic", api: "anthropic-messages", keyUrl: "https://bigmodel.cn/coding-plan/personal/overview" },
];

const MODELS: ModelDto[] = [
  {
    id: "Qwen3.8",
    provider: "tama",
    contextWindow: 128000,
    supportsThinking: true,
    thinkingLevels: ["high", "medium", "low"],
    supportsTools: true,
    selectable: true,
  },
];

/** Render the section with harmless defaults; each case overrides what it pins. */
function renderSection(
  props: Partial<Parameters<typeof ProviderSection>[0]> = {},
) {
  const handlers = {
    onCommitField: vi.fn(),
    onRefresh: vi.fn().mockResolvedValue(undefined),
    onRemove: vi.fn(),
    onAdd: vi.fn(),
    onSave: vi.fn(),
  };
  const utils = render(
    <ProviderSection
      settings={settingsWith()}
      models={MODELS}
      knownProviders={KNOWN}
      budgets={{}}
      thinkingLevelUnion={["high", "medium", "low"]}
      storedLevelOutsideUnion={null}
      {...handlers}
      {...props}
    />,
  );
  return { ...utils, ...handlers };
}

describe("ProviderSection (the Models section — ADR 0024 quick-add)", () => {
  // 1
  it("renders nothing when settings have not loaded", () => {
    const { container } = renderSection({ settings: null });
    expect(container.innerHTML).toBe("");
  });

  // 2
  it("hosts a Model defaults card above the provider list", () => {
    renderSection();
    const card = screen.getByTestId("model-defaults-card");
    const providerName = screen.getByDisplayValue("Tama");
    // The card holds the two defaults and sits above the provider rows.
    expect(card.contains(screen.getByRole("button", { name: "Default model" }))).toBe(true);
    expect(
      screen.getByRole("combobox", { name: "Default thinking level" }).closest(
        '[data-testid="model-defaults-card"]',
      ),
    ).toBe(card);
    expect(
      card.compareDocumentPosition(providerName) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  // 3
  it("offers the Default model picker inside the Model defaults card", () => {
    renderSection();
    expect(screen.getByRole("button", { name: "Default model" })).toBeTruthy();
  });

  // 4
  it("offers the Default thinking level select with the union and commits the choice", () => {
    const { onSave } = renderSection();
    const trigger = screen.getByRole("combobox", {
      name: "Default thinking level",
    });
    fireEvent.click(trigger);
    fireEvent.click(screen.getByRole("option", { name: "medium" }));
    expect(onSave).toHaveBeenCalledWith({ defaultThinkingLevel: "medium" });
  });

  // 5
  it("commits null for the Model default thinking level option", () => {
    const { onSave } = renderSection({
      settings: settingsWith({ defaultThinkingLevel: "high" }),
    });
    fireEvent.click(
      screen.getByRole("combobox", { name: "Default thinking level" }),
    );
    fireEvent.click(screen.getByRole("option", { name: "Model default" }));
    expect(onSave).toHaveBeenCalledWith({ defaultThinkingLevel: null });
  });

  // 6
  it("keeps a stored thinking level outside the union as its own disabled option", () => {
    renderSection({
      settings: settingsWith({ defaultThinkingLevel: "ultra" }),
      storedLevelOutsideUnion: "ultra",
    });
    const trigger = screen.getByRole("combobox", {
      name: "Default thinking level",
    });
    fireEvent.click(trigger);
    const ultra = screen.getByRole("option", { name: "ultra" });
    expect(ultra.getAttribute("aria-disabled")).toBe("true");
    expect(trigger.textContent).toContain("ultra");
  });

  // 7
  it("renders the eight featured logo buttons with Add <name> labels", () => {
    renderSection();
    for (const name of [
      "OpenAI",
      "Anthropic",
      "xAI",
      "OpenRouter",
      "DeepSeek",
      "Kimi",
      "MiniMax",
      "Z.ai",
    ]) {
      expect(
        screen.getByRole("button", { name: `Add ${name}` }),
      ).toBeTruthy();
    }
  });

  // 8
  it("a featured logo button appends its pre-filled row through onAdd", () => {
    const { onAdd } = renderSection();
    fireEvent.click(screen.getByRole("button", { name: "Add Anthropic" }));
    expect(onAdd).toHaveBeenCalledWith({
      name: "Anthropic",
      baseUrl: "https://api.anthropic.com/v1",
      api: "anthropic-messages",
      keyUrl: "https://console.anthropic.com/settings/keys",
    });
  });

  // 9
  it("the More providers select lists only the non-featured templates", () => {
    renderSection();
    fireEvent.click(screen.getByRole("combobox", { name: "More providers" }));
    const options = screen.getAllByRole("option").map((o) => o.textContent);
    // `zai-api` and `bigmodel` are non-featured, so they are offered here.
    expect(options).toContain("Z.ai API — OpenAI-compatible");
    expect(options).toContain("BigModel — Anthropic");
    // No featured provider is duplicated in the select.
    expect(options.some((o) => o?.startsWith("Anthropic —"))).toBe(false);
    expect(options.some((o) => o?.startsWith("OpenAI —"))).toBe(false);
  });

  // 10
  it("selecting a More providers item appends that row immediately", () => {
    const { onAdd } = renderSection();
    fireEvent.click(screen.getByRole("combobox", { name: "More providers" }));
    fireEvent.click(screen.getByRole("option", { name: "BigModel — Anthropic" }));
    expect(onAdd).toHaveBeenCalledWith({
      name: "BigModel",
      baseUrl: "https://open.bigmodel.cn/api/anthropic",
      api: "anthropic-messages",
      keyUrl: "https://bigmodel.cn/coding-plan/personal/overview",
    });
  });

  // 11
  it("the More providers select always shows its placeholder (value is empty)", () => {
    renderSection();
    const trigger = screen.getByRole("combobox", { name: "More providers" });
    expect(trigger.textContent).toContain("More providers");
  });

  // 12
  it("the Custom provider button appends a blank editable row", () => {
    const { onAdd } = renderSection();
    fireEvent.click(screen.getByRole("button", { name: "Custom provider" }));
    expect(onAdd).toHaveBeenCalledWith();
  });

  // 13
  it("the removed Known provider picker and its Add button are gone", () => {
    renderSection();
    expect(
      screen.queryByRole("combobox", { name: "Known provider" }),
    ).toBeNull();
    expect(screen.queryByRole("button", { name: "Add" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Add provider" })).toBeNull();
  });

  // 14
  it("a zero-provider document shows the empty state and the quick-add block", () => {
    renderSection({ settings: settingsWith({ providers: [] }) });
    expect(
      screen.getByText("No providers yet — add one to connect a model provider."),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add OpenAI" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Custom provider" })).toBeTruthy();
  });
});
