import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import ExternalHarnessesPanel from "./ExternalHarnessesPanel";
import type { AppSettings, ExternalHarnessConfig } from "@/lib/tauri";

function makeMinimalSettings(externalHarnesses: ExternalHarnessConfig[] = []): AppSettings {
  return { externalHarnesses } as unknown as AppSettings;
}

describe("ExternalHarnessesPanel", () => {
  it("adds the Antigravity (agy acp) preset and triggers model refresh", () => {
    const onSave = vi.fn();
    const onRefresh = vi.fn().mockResolvedValue(undefined);

    render(
      <ExternalHarnessesPanel
        settings={makeMinimalSettings([])}
        models={[]}
        onSave={onSave}
        onRefresh={onRefresh}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Add Antigravity (agy acp)" }));

    expect(onSave.mock.calls[0][0]).toEqual({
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
    });
    expect(onRefresh).not.toHaveBeenCalled();
    onSave.mock.calls[0][1](true);
    expect(onRefresh).toHaveBeenCalledWith("antigravity");
  });

  it("displays discovered model count and supports removing a harness", () => {
    const onSave = vi.fn();
    const onRefresh = vi.fn().mockResolvedValue(undefined);
    const harness: ExternalHarnessConfig = {
      id: "antigravity",
      name: "Antigravity",
      command: "agy",
      args: ["acp"],
      env: {},
      enabled: true,
      autoApprove: false,
      models: [],
    };

    render(
      <ExternalHarnessesPanel
        settings={makeMinimalSettings([harness])}
        models={[
          {
            id: "gemini-4-neon",
            provider: "antigravity",
            contextWindow: 128000,
            supportsThinking: true,
            thinkingLevels: ["low", "high"],
            supportsTools: true,
            selectable: true,
          },
        ]}
        onSave={onSave}
        onRefresh={onRefresh}
      />,
    );

    expect(screen.getByText("1 model")).toBeTruthy();
    expect(
      (screen.getByRole("button", { name: "Add Antigravity (agy acp)" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: "Remove Antigravity" }));
    expect(onSave.mock.calls[0][0]).toEqual({ externalHarnesses: [] });
  });
});

it("adds Codex ACP once, without agy's subcommand or automatic approval", () => {
  const onSave = vi.fn();
  const onRefresh = vi.fn();
  const props = { models: [], onSave, onRefresh };
  const view = render(<ExternalHarnessesPanel {...props} settings={makeMinimalSettings()} />);
  const add = () => screen.getByRole("button", { name: /Add Codex/ });
  fireEvent.click(add());
  const saved = onSave.mock.calls[0][0];
  expect(saved.externalHarnesses).toEqual([{
    id: "codex-acp", name: "Codex", command: "codex-acp", args: [],
    enabled: true, autoApprove: false, models: [], env: {},
  }]);
  expect(onRefresh).not.toHaveBeenCalled();
  onSave.mock.calls[0][1](true);
  expect(onRefresh).toHaveBeenCalledWith("codex-acp");
  view.rerender(<ExternalHarnessesPanel {...props} settings={makeMinimalSettings(saved.externalHarnesses)} />);
  expect((add() as HTMLButtonElement).disabled).toBe(true);
});
