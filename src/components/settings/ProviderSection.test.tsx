const managed = vi.hoisted(() => vi.fn());


import { describe, expect, it, vi, beforeAll, afterEach } from "vitest";
import { cleanup, waitFor, fireEvent, render, screen } from "@testing-library/react";
import ProviderSection from "./ProviderSection";
import type { AppSettings, KnownProvider, ModelDto } from "@/lib/tauri";

vi.mock("../../lib/tauri", async () => {
  const actual =
    await vi.importActual<Record<string, unknown>>("../../lib/tauri");
  return { ...actual, externalOpen: vi.fn(), prepareCodex: managed };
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
    sessionNamingEnabled: true,
    sessionNamingModel: null,
    sessionNamingReasoning: null,
    attentionAlertsEnabled: true,
    attentionAlertDelaySecs: 15,
    attentionAlertSound: "pop",
    primaryMode: "spaces",
    ...overrides,
  } as AppSettings;
}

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

describe("ProviderSection (Settings → Models overhaul)", () => {
  it("renders nothing when settings have not loaded", () => {
    const { container } = renderSection({ settings: null });
    expect(container.innerHTML).toBe("");
  });

  it("shows New sessions defaults above scannable Connections rows, opening the editor only on click", () => {
    renderSection();
    const card = screen.getByTestId("model-defaults-card");
    const rowButton = screen.getByRole("button", { name: "Edit provider Tama" });
    expect(card.contains(screen.getByRole("button", { name: "Default model" }))).toBe(true);
    expect(
      card.compareDocumentPosition(rowButton) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    // Credentials form is NOT open until the user selects the connection.
    expect(screen.queryByDisplayValue("Tama")).toBeNull();
    fireEvent.click(rowButton);
    expect(screen.getByDisplayValue("Tama")).toBeTruthy();
    expect(screen.getByLabelText("API key")).toBeTruthy();
  });

  it("surfaces Auto-approve on warning directly on external harness rows", () => {
    renderSection({
      settings: settingsWith({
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
      }),
    });
    expect(screen.getByText("Antigravity")).toBeTruthy();
    expect(screen.getByText("Auto-approve on")).toBeTruthy();
  });

  it("offers Default thinking level with union, Model default null commit, and stale disabled option", () => {
    const { onSave } = renderSection();
    fireEvent.click(
      screen.getByRole("combobox", { name: "Default thinking level" }),
    );
    fireEvent.click(screen.getByRole("option", { name: "medium" }));
    expect(onSave).toHaveBeenCalledWith({ defaultThinkingLevel: "medium" });

    cleanup();
    const { onSave: onSave2 } = renderSection({
      settings: settingsWith({ defaultThinkingLevel: "high" }),
    });
    fireEvent.click(
      screen.getByRole("combobox", { name: "Default thinking level" }),
    );
    fireEvent.click(screen.getByRole("option", { name: "Model default" }));
    expect(onSave2).toHaveBeenCalledWith({ defaultThinkingLevel: null });

    cleanup();
    renderSection({
      settings: settingsWith({ defaultThinkingLevel: "ultra" }),
      storedLevelOutsideUnion: "ultra",
    });
    const trigger = screen.getByRole("combobox", {
      name: "Default thinking level",
    });
    fireEvent.click(trigger);
    expect(
      screen.getByRole("option", { name: "ultra" }).getAttribute("aria-disabled"),
    ).toBe("true");
  });

  it("opens Add connection dialog with the 8 featured logo buttons, More providers, Custom provider, and ACP harnesses", () => {
    const { onAdd } = renderSection();
    // Creation buttons are hidden behind "+ Add connection" when connections exist.
    expect(screen.queryByRole("button", { name: "Add Anthropic" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Add connection" }));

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
      expect(screen.getByRole("button", { name: `Add ${name}` })).toBeTruthy();
    }
    expect(
      screen.getByRole("button", { name: "Add Antigravity (agy acp)" }),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Add Anthropic" }));
    expect(onAdd).toHaveBeenCalledWith({
      name: "Anthropic",
      baseUrl: "https://api.anthropic.com/v1",
      api: "anthropic-messages",
      keyUrl: "https://console.anthropic.com/settings/keys",
    });
  });

  it("More providers lists only non-featured templates and Custom provider appends a blank row", () => {
    const { onAdd } = renderSection();
    fireEvent.click(screen.getByRole("button", { name: "Add connection" }));
    fireEvent.click(screen.getByRole("combobox", { name: "More providers" }));
    const options = screen.getAllByRole("option").map((o) => o.textContent);
    expect(options).toContain("Z.ai API — OpenAI-compatible");
    expect(options).toContain("BigModel — Anthropic");
    expect(options.some((o) => o?.startsWith("Anthropic —"))).toBe(false);

    fireEvent.click(
      screen.getByRole("option", { name: "BigModel — Anthropic" }),
    );
    expect(onAdd).toHaveBeenCalledWith({
      name: "BigModel",
      baseUrl: "https://open.bigmodel.cn/api/anthropic",
      api: "anthropic-messages",
      keyUrl: "https://bigmodel.cn/coding-plan/personal/overview",
    });

    fireEvent.click(screen.getByRole("button", { name: "Add connection" }));
    fireEvent.click(screen.getByRole("button", { name: "Custom provider" }));
    expect(onAdd).toHaveBeenLastCalledWith();
  });

  it("shows quick-add choices immediately inline when zero connections are configured", () => {
    renderSection({
      settings: settingsWith({ providers: [], externalHarnesses: [] }),
    });
    expect(
      screen.getByText(/No providers yet/i),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add OpenAI" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Custom provider" })).toBeTruthy();
  });

  it("keeps Onboarding providersOnly mode immediately editable with featured quick-add buttons", () => {
    renderSection({ providersOnly: true });
    expect(screen.getByDisplayValue("Tama")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add OpenAI" })).toBeTruthy();
    expect(screen.queryByTestId("model-defaults-card")).toBeNull();
  });

  it("resets API key visibility when switching between providers", () => {
    const secondProvider = {
      id: "beta",
      name: "Beta",
      baseUrl: "https://beta.example/v1",
      apiKey: "secret-beta",
      api: "openai-completions" as const,
      keyUrl: null,
    };
    renderSection({
      settings: settingsWith({ providers: [tamaProvider, secondProvider] }),
    });

    fireEvent.click(screen.getByRole("button", { name: "Edit provider Tama" }));
    const tamaKeyInput = screen.getByLabelText("API key") as HTMLInputElement;
    expect(tamaKeyInput.type).toBe("password");
    fireEvent.click(screen.getByRole("button", { name: "Show API key" }));
    expect(tamaKeyInput.type).toBe("text");

    fireEvent.click(screen.getByRole("button", { name: "Edit provider Beta" }));
    const betaKeyInput = screen.getByLabelText("API key") as HTMLInputElement;
    expect(betaKeyInput.type).toBe("password");
  });

  it("does not select an old provider if onAdd does not synchronously append, then selects the new one on arrival", () => {
    const { rerender, onAdd } = renderSection();
    fireEvent.click(screen.getByRole("button", { name: "Add connection" }));
    fireEvent.click(screen.getByRole("button", { name: "Add Anthropic" }));
    expect(onAdd).toHaveBeenCalledTimes(1);

    // Editor must not open for the old provider Tama before the new provider lands.
    expect(screen.queryByTestId("provider-editor-tama")).toBeNull();

    const anthropicProvider = {
      id: "anthropic",
      name: "Anthropic",
      baseUrl: "https://api.anthropic.com/v1",
      apiKey: "",
      api: "anthropic-messages" as const,
      keyUrl: "https://console.anthropic.com/settings/keys",
    };
    rerender(
      <ProviderSection
        settings={settingsWith({ providers: [tamaProvider, anthropicProvider] })}
        models={MODELS}
        knownProviders={KNOWN}
        budgets={{}}
        thinkingLevelUnion={["high", "medium", "low"]}
        storedLevelOutsideUnion={null}
        onCommitField={vi.fn()}
        onRefresh={vi.fn().mockResolvedValue(undefined)}
        onRemove={vi.fn()}
        onAdd={onAdd}
        onSave={vi.fn()}
      />,
    );
    expect(screen.getByTestId("provider-editor-anthropic")).toBeTruthy();
  });

  it("requires confirmation before removing an external harness", () => {
    const { onSave } = renderSection({
      settings: settingsWith({
        externalHarnesses: [
          {
            id: "antigravity",
            name: "Antigravity",
            command: "agy",
            args: ["acp"],
            env: {},
            enabled: true,
            autoApprove: false,
            models: [],
          },
        ],
      }),
    });

    fireEvent.click(
      screen.getByRole("button", { name: "Edit harness Antigravity" }),
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Remove Antigravity" }),
    );
    // Not removed yet — confirmation dialog is shown.
    expect(onSave).not.toHaveBeenCalled();
    expect(screen.getByText("Remove external harness Antigravity?")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Remove" }));
    expect(onSave).toHaveBeenCalledWith({ externalHarnesses: [] });
  });
});

it("adds Codex from the connection dialog and discovers models after saving", async () => {
  managed.mockResolvedValueOnce({
    id: "codex-acp", name: "Codex", enabled: true, autoApprove: false, models: [],
    command: "/local/node", args: ["/local/codex-acp.mjs"], env: { CODEX_PATH: "/local/bin/codex" },
  });
  const { onSave, onRefresh } = renderSection();
  fireEvent.click(screen.getByRole("button", { name: "Add connection" }));
  fireEvent.click(screen.getByRole("button", { name: "Add Codex (codex-acp)" }));
  expect(onSave).not.toHaveBeenCalled();
  await waitFor(() => expect(onSave).toHaveBeenCalledTimes(1));
  expect(onSave.mock.calls[0][0].externalHarnesses).toEqual([
    expect.objectContaining({ id: "codex-acp", command: "/local/node", args: ["/local/codex-acp.mjs"], autoApprove: false }),
  ]);
  expect(onRefresh).not.toHaveBeenCalled();
  onSave.mock.calls[0][1](true);
  expect(onRefresh).toHaveBeenCalledWith("codex-acp");
});

  it("reports installation failure without saving a broken connection", async () => {
  managed.mockRejectedValueOnce(new Error("Could not download Node.js"));
  const { onSave, onRefresh } = renderSection({ settings: settingsWith({ providers: [] }) });
  fireEvent.click(screen.getByRole("button", { name: /Add Codex/ }));
  expect((await screen.findByRole("alert")).textContent).toContain("Could not download Node.js");
  expect(onSave).not.toHaveBeenCalled();
  expect(onRefresh).not.toHaveBeenCalled();
});

  it("shows 0 models instead of unreachable when a provider is connected with zero models", () => {
    renderSection({
      models: [],
      providerStatuses: { tama: true },
    });

    expect(screen.queryByText("unreachable")).toBeNull();
    const listStatus = screen.getByText("0 models");
    expect(listStatus).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Edit provider Tama" }));
    expect(screen.queryByText("unreachable")).toBeNull();
    expect(screen.getAllByText("0 models")).toHaveLength(2);
  });

  it("still shows unreachable when a provider failed discovery", () => {
    renderSection({
      models: [],
      providerStatuses: { tama: false },
    });

    expect(screen.getByText("unreachable")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit provider Tama" }));
    expect(screen.getAllByText("unreachable")).toHaveLength(2);
  });

  it("shows 0 models in providersOnly onboarding mode when connected with zero models", () => {
    renderSection({
      providersOnly: true,
      models: [],
      providerStatuses: { tama: true },
    });

    expect(screen.queryByText("unreachable")).toBeNull();
    expect(screen.getByText("0 models")).toBeTruthy();
  });
