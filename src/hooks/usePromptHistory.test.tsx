import { describe, expect, it } from "vitest";
import { useRef, useState } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import { sentPromptsOf, usePromptHistory } from "./usePromptHistory";

function Harness({
  scopeKey,
  history,
  initialDraft = "",
}: {
  scopeKey: string;
  history: string[];
  initialDraft?: string;
}) {
  const [draft, setDraft] = useState(initialDraft);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const { handleHistoryKeyDown, resetHistory } = usePromptHistory({
    scopeKey,
    history,
    draft,
    setDraft,
    textareaRef,
  });

  return (
    <textarea
      ref={textareaRef}
      aria-label="prompt"
      value={draft}
      onChange={(e) => {
        resetHistory();
        setDraft(e.target.value);
      }}
      onKeyDown={(e) => {
        handleHistoryKeyDown(e);
      }}
    />
  );
}

describe("usePromptHistory", () => {
  it("walks backward with ArrowUp and forward with ArrowDown, restoring the unsent draft", () => {
    render(
      <Harness
        scopeKey="s1"
        history={["first prompt", "second prompt", "third prompt"]}
        initialDraft="unsent work"
      />,
    );
    const input = screen.getByLabelText("prompt") as HTMLTextAreaElement;
    input.setSelectionRange(0, 0);

    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(input.value).toBe("third prompt");

    input.setSelectionRange(0, 0);
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(input.value).toBe("second prompt");

    input.setSelectionRange(0, 0);
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(input.value).toBe("first prompt");

    // Pressing ArrowUp past oldest stays on oldest
    input.setSelectionRange(0, 0);
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(input.value).toBe("first prompt");

    // ArrowDown walks back forward
    input.setSelectionRange(input.value.length, input.value.length);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input.value).toBe("second prompt");

    input.setSelectionRange(input.value.length, input.value.length);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input.value).toBe("third prompt");

    // ArrowDown past newest restores the stashed unsent draft
    input.setSelectionRange(input.value.length, input.value.length);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input.value).toBe("unsent work");
  });

  it("does not hijack ArrowUp when caret is on line 2 of a multi-line draft", () => {
    render(
      <Harness
        scopeKey="s1"
        history={["old prompt"]}
        initialDraft={"line one\nline two"}
      />,
    );
    const input = screen.getByLabelText("prompt") as HTMLTextAreaElement;
    input.setSelectionRange(input.value.length, input.value.length);

    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(input.value).toBe("line one\nline two");
  });

  it("extracts only non-empty user prompts in chronological order", () => {
    const prompts = sentPromptsOf([
      { kind: "user", text: "one", at: 1 },
      { kind: "agent-text", messageId: "m1", text: "reply", at: 2 },
      { kind: "user", text: "   ", at: 3 },
      { kind: "user", text: "two", at: 4 },
    ]);
    expect(prompts).toEqual(["one", "two"]);
  });
});
