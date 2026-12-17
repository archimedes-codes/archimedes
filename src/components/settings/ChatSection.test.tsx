import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { AppSettings, ModelDto } from "@/lib/tauri";
import { makeSettings } from "@/test/fixtures/settings";
import ChatSection from "./ChatSection";

const MODELS: ModelDto[] = [
  {
    id: "claude-sonnet-4",
    provider: "anthropic",
    contextWindow: 200_000,
    supportsThinking: true,
    thinkingLevels: ["low", "medium", "high"],
    supportsTools: true,
    selectable: true,
  },
  {
    id: "gpt-4o",
    provider: "openai",
    contextWindow: 128_000,
    supportsThinking: false,
    thinkingLevels: [],
    supportsTools: true,
    selectable: true,
  },
];

function renderSection(
  overrides: Partial<AppSettings> = {},
  props: {
    shellSandboxAvailable?: boolean;
    shellSandboxSupported?: boolean;
    thinkingLevelUnion?: string[];
  } = {},
) {
  const onSave = vi.fn();
  const settings = makeSettings(overrides);
  render(
    <ChatSection
      settings={settings}
      models={MODELS}
      thinkingLevelUnion={props.thinkingLevelUnion ?? ["low", "medium", "high"]}
      shellSandboxAvailable={props.shellSandboxAvailable ?? true}
      shellSandboxSupported={props.shellSandboxSupported ?? true}
      onSave={onSave}
    />,
  );
  return { onSave, settings };
}

describe("ChatSection (Settings → Chat)", () => {
  afterEach(() => {
    cleanup();
  });

  it("renders model defaults, capability switches (all off), and dedicated Chat permissions", () => {
    renderSection();

    expect(screen.getByTestId("chat-model-defaults-card")).toBeTruthy();
    expect(screen.getByTestId("chat-capabilities-card")).toBeTruthy();
    expect(screen.getByTestId("chat-permissions-card")).toBeTruthy();
    // Card 4 (ADR 0148): the memories panel. Its ROWS are not asserted here — the
    // subject of that panel is `ChatMemoriesCard.test.tsx`, and a mount read is in
    // flight by the time this runs.
    expect(screen.getByTestId("chat-memories-card")).toBeTruthy();

    for (const label of [
      "Allow file editing",
      "Allow shell commands",
      "Allow Code Mode",
      "Allow subagents",
      "Allow MCP servers",
    ]) {
      const toggle = screen.getByRole("switch", { name: label });
      expect(toggle.getAttribute("aria-checked")).toBe("false");
    }

    // Chat memory is the ONE switch in this card that ships ON (the backend's
    // `default = "default_true"`, and `makeSettings` mirrors it), so it is checked
    // where the five above are not.
    expect(
      screen.getByRole("switch", { name: "Chat memory" }).getAttribute(
        "aria-checked",
      ),
    ).toBe("true");

    expect(
      screen.getByRole("combobox", { name: "Reads" }).textContent,
    ).toContain("Sandboxed");
    expect(
      screen.getByRole("combobox", { name: "Writes" }).textContent,
    ).toContain("Sandboxed");
    expect(
      screen.getByRole("combobox", { name: "Shell" }).textContent,
    ).toContain("Ask me");
  });

  it("saves the default Chat model and clears back to App default", () => {
    const { onSave, settings } = renderSection();

    // Open the ModelPicker dialog and choose openai/gpt-4o.
    fireEvent.click(screen.getByRole("button", { name: "Default Chat model" }));
    fireEvent.click(screen.getByText("gpt-4o"));

    expect(onSave).toHaveBeenCalledWith({
      chat: { ...settings.chat, defaultModel: "openai/gpt-4o" },
    });

    // Clearing back to App default saves `defaultModel: null`.
    cleanup();
    const seeded = makeSettings({
      chat: { ...settings.chat, defaultModel: "openai/gpt-4o" },
    });
    const onSave2 = vi.fn();
    render(
      <ChatSection
        settings={seeded}
        models={MODELS}
        thinkingLevelUnion={["low", "medium", "high"]}
        shellSandboxAvailable
        shellSandboxSupported
        onSave={onSave2}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Default Chat model" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByText("App default"));
    expect(onSave2).toHaveBeenCalledWith({
      chat: { ...seeded.chat, defaultModel: null },
    });
  });

  it("saves the default Chat thinking level", () => {
    const { onSave, settings } = renderSection();

    fireEvent.click(
      screen.getByRole("combobox", { name: "Default Chat thinking level" }),
    );
    fireEvent.click(screen.getByRole("option", { name: "high" }));

    expect(onSave).toHaveBeenCalledWith({
      chat: { ...settings.chat, defaultThinkingLevel: "high" },
    });
  });

  it("toggles each capability switch and persists the updated chat object", () => {
    const cases: [string, keyof AppSettings["chat"]][] = [
      ["Allow file editing", "allowFileEdits"],
      ["Allow shell commands", "allowShell"],
      ["Allow Code Mode", "allowCodemode"],
      ["Allow subagents", "allowSubagents"],
      ["Allow MCP servers", "allowMcp"],
      // ADR 0148's switch, in the same table: it is a `ChatSettings` field like the
      // five above, it writes through the same `updateChat`, and the assertion below
      // is `NOT` a `true` — the fixture ships it ON, so the click turns it OFF.
      ["Chat memory", "memoryEnabled"],
    ];

    for (const [label, key] of cases) {
      cleanup();
      const { onSave, settings } = renderSection();
      fireEvent.click(screen.getByRole("switch", { name: label }));
      expect(onSave).toHaveBeenCalledWith({
        chat: {
          ...settings.chat,
          [key]: !settings.chat[key],
        },
      });
    }
  });

  it("says what the Chat memory switch does NOT do, in its own description", () => {
    renderSection();

    // The description is the only place a user learns the boundary, and the two
    // halves of it are the two that could be written wrong: turning the switch off
    // stops the DIGEST being injected, and it does not remove the `remember` verb
    // nor delete a single stored row. The sentence a reader must NOT find is "the
    // model cannot remember" — false either way the switch reads.
    const card = screen.getByTestId("chat-capabilities-card");
    const description = within(card)
      .getByText(/stops the digest being injected/i)
      .textContent;
    expect(description).toContain("remember");
    expect(description).toMatch(/nothing here deletes anything/i);
    expect(screen.queryByText(/cannot remember/i)).toBeNull();
  });

  it("updates Chat filePolicy directions independently without touching global filePolicy", () => {
    const { onSave, settings } = renderSection();

    fireEvent.click(screen.getByRole("combobox", { name: "Reads" }));
    fireEvent.click(screen.getByRole("option", { name: "Don't ask me" }));
    expect(onSave).toHaveBeenLastCalledWith({
      chat: {
        ...settings.chat,
        filePolicy: { ...settings.chat.filePolicy, reads: "allow" },
      },
    });
    expect(onSave.mock.calls[0]?.[0]).not.toHaveProperty("filePolicy");

    fireEvent.click(screen.getByRole("combobox", { name: "Writes" }));
    fireEvent.click(screen.getByRole("option", { name: "Ask me" }));
    expect(onSave).toHaveBeenLastCalledWith({
      chat: {
        ...settings.chat,
        filePolicy: { ...settings.chat.filePolicy, writes: "ask" },
      },
    });

    fireEvent.click(screen.getByRole("combobox", { name: "Shell" }));
    fireEvent.click(screen.getByRole("option", { name: "Sandboxed" }));
    expect(onSave).toHaveBeenLastCalledWith({
      chat: {
        ...settings.chat,
        filePolicy: { ...settings.chat.filePolicy, shell: "sandboxed" },
      },
    });
  });

  it("hides Shell Sandboxed off Linux and names a stored sandboxed value honestly", () => {
    const base = makeSettings();
    renderSection(
      {
        chat: {
          ...base.chat,
          filePolicy: { ...base.chat.filePolicy, shell: "sandboxed" },
        },
      },
      { shellSandboxAvailable: false, shellSandboxSupported: false },
    );

    const shellTrigger = screen.getByRole("combobox", { name: "Shell" });
    expect(shellTrigger.textContent).toContain("Sandboxed (unavailable here)");
    fireEvent.click(shellTrigger);
    expect(screen.queryByRole("option", { name: "Sandboxed" })).toBeNull();
  });

  it("shows Landlock unavailability note on Linux when kernel cannot sandbox", () => {
    renderSection(
      {},
      { shellSandboxAvailable: true, shellSandboxSupported: false },
    );

    const card = screen.getByTestId("chat-permissions-card");
    expect(
      within(card).getByText(/Landlock not supported/i),
    ).toBeTruthy();
  });

  it("renders nothing when settings have not loaded yet", () => {
    const { container } = render(
      <ChatSection
        settings={null}
        models={MODELS}
        thinkingLevelUnion={["low", "high"]}
        shellSandboxAvailable
        shellSandboxSupported
        onSave={vi.fn()}
      />,
    );
    expect(container.firstChild).toBeNull();
  });
});
