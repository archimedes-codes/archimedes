import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import ComposerRow from "./ComposerRow";
import type { ComposerPrefix } from "../../lib/skills";

afterEach(() => {
  cleanup();
});

function renderComposer({
  draft = "",
  picker = null,
  setDraft = vi.fn(),
  setPicker = vi.fn(),
  composerEnabled = true,
}: {
  draft?: string;
  picker?: { prefix: ComposerPrefix; query: string; index: number } | null;
  setDraft?: (value: string) => void;
  setPicker?: (
    value: { prefix: ComposerPrefix; query: string; index: number } | null,
  ) => void;
  composerEnabled?: boolean;
} = {}) {
  const composerRef = createRef<HTMLTextAreaElement>();
  render(
    <ComposerRow
      composerRef={composerRef}
      draft={draft}
      setDraft={setDraft}
      picker={picker}
      setPicker={setPicker}
      filtered={[]}
      completionPending={false}
      activeIndex={0}
      selectMention={vi.fn()}
      attachments={[]}
      removeAttachment={vi.fn()}
      handlePaste={vi.fn()}
      handleDrop={vi.fn()}
      handleAttachClick={vi.fn(() => Promise.resolve())}
      send={vi.fn(() => Promise.resolve())}
      composerEnabled={composerEnabled}
      composerLocked={false}
      imageCapable={true}
      hasImages={false}
      agentState="idle"
      workingOrInTurn={false}
      spinnerStyle="typing"
      quip="Working..."
    />,
  );
  return { setDraft, setPicker, composerRef };
}

describe("ComposerRow — Skills ($) and Agents (@) trigger buttons", () => {
  it("clicking Skills inserts $ and opens the $ mention picker", () => {
    const { setDraft, setPicker } = renderComposer({ draft: "" });
    fireEvent.click(screen.getByRole("button", { name: "Skills" }));
    expect(setDraft).toHaveBeenCalledWith("$");
    expect(setPicker).toHaveBeenCalledWith({ prefix: "$", query: "", index: 0 });
  });

  it("clicking Agents inserts @ with a leading space after existing text", () => {
    const { setDraft, setPicker, composerRef } = renderComposer({
      draft: "Investigate",
    });
    composerRef.current!.setSelectionRange(11, 11);
    fireEvent.click(screen.getByRole("button", { name: "Agents" }));
    expect(setDraft).toHaveBeenCalledWith("Investigate @");
    expect(setPicker).toHaveBeenCalledWith({ prefix: "@", query: "", index: 0 });
  });

  it("clicking Agents while the bare $ picker is open swaps $ to @ in place", () => {
    const { setDraft, setPicker, composerRef } = renderComposer({
      draft: "Run $",
      picker: { prefix: "$", query: "", index: 0 },
    });
    composerRef.current!.setSelectionRange(5, 5);
    fireEvent.click(screen.getByRole("button", { name: "Agents" }));
    expect(setDraft).toHaveBeenCalledWith("Run @");
    expect(setPicker).toHaveBeenCalledWith({ prefix: "@", query: "", index: 0 });
  });

  it("clicking Skills again while bare $ picker is open removes the bare $ and closes the picker", () => {
    const { setDraft, setPicker, composerRef } = renderComposer({
      draft: "$",
      picker: { prefix: "$", query: "", index: 0 },
    });
    composerRef.current!.setSelectionRange(1, 1);
    fireEvent.click(screen.getByRole("button", { name: "Skills" }));
    expect(setDraft).toHaveBeenCalledWith("");
    expect(setPicker).toHaveBeenCalledWith(null);
  });

  it("renders stylized inline mention chips in the synced composer backdrop for skills, agents, and files", () => {
    renderComposer({
      draft: "Run $add-idea-to-backlog with @explore on src/App.tsx",
    });
    const backdrop = screen.getByTestId("composer-highlight-backdrop");
    expect(backdrop.querySelector('[data-mention-chip="skill"]')?.textContent).toBe(
      "$add-idea-to-backlog",
    );
    expect(backdrop.querySelector('[data-mention-chip="agent"]')?.textContent).toBe(
      "@explore",
    );
    expect(backdrop.querySelector('[data-mention-chip="file"]')?.textContent).toBe(
      "src/App.tsx",
    );
  });
});
