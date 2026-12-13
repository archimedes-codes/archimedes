import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import AskQuestionCard, { isAskRowRenderable } from "./AskQuestionCard";
import type { InteractiveRequestData } from "../store/interactive";
import { useInteractive } from "../store/interactive";
import { useSubagents } from "../store/subagents";
import { resetStores } from "../test/resetStores";

// Mock the Tauri IPC layer; everything else (stores) is the real code.
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    respondInteractiveRequest: vi.fn().mockResolvedValue(undefined),
  };
});

import { respondInteractiveRequest } from "../lib/tauri";

const mockedRespond = vi.mocked(respondInteractiveRequest);

const singleRequest = {
  requestId: "r1",
  method: "ask" as const,
  source: "main",
  params: {
    questions: [
      {
        id: "q1",
        question: "Which color?",
        options: [{ label: "Red" }, { label: "Blue" }],
      },
    ],
  },
};

const twoQuestionRequest = {
  requestId: "r1",
  method: "ask" as const,
  source: "main",
  params: {
    questions: [
      {
        id: "q1",
        question: "Which color?",
        options: [{ label: "Red" }, { label: "Blue" }],
      },
      {
        id: "q2",
        question: "Which shape?",
        options: [{ label: "Square" }, { label: "Circle" }],
      },
    ],
  },
};

const originalScrollIntoView = Element.prototype.scrollIntoView;

beforeEach(() => {
  resetStores();
  mockedRespond.mockReset();
  mockedRespond.mockResolvedValue(undefined);
  // NOT the shared `setup.tsx` stub: this file asserts that `scrollIntoView`
  // is NOT called on option selection, so each case needs a FRESH mock, and the
  // `afterEach` below restores what was there at import. `src/test/setup.tsx`'s
  // own deletion checklist names this file for exactly that reason.
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  if (originalScrollIntoView === undefined) {
    Reflect.deleteProperty(Element.prototype, "scrollIntoView");
  } else {
    Element.prototype.scrollIntoView = originalScrollIntoView;
  }
  vi.restoreAllMocks();
});

describe("AskQuestionCard", () => {
  it("renders the question, preset options, inline Other input, and fixed note input up front", () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    expect(screen.getByText("Which color?")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Red" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Blue" })).toBeTruthy();
    expect(
      screen.getByPlaceholderText("Other (type your own)..."),
    ).toBeTruthy();
    expect(
      screen.getByPlaceholderText("Add more info (optional)..."),
    ).toBeTruthy();
    // Single-question ask renders no step pills.
    expect(screen.queryByRole("button", { name: /^Question 1/ })).toBeNull();
    // Both inputs are mounted before any click (zero layout shift on click).
    expect(container.querySelectorAll("input")).toHaveLength(2);
  });

  it("cancels and clears a request it has no questions to draw, instead of stranding the session on an invisible gate", async () => {
    useInteractive.getState().addRequest("s1", {
      ...singleRequest,
      params: { questions: [] },
    });
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    expect(container.firstChild).toBeNull();
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: true,
        results: [],
      }),
    );
    await waitFor(() =>
      expect(useInteractive.getState().requests["s1"]).toHaveLength(0),
    );
  });

  it("does not auto-cancel a request that has questions", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    await new Promise((r) => setTimeout(r, 50));
    expect(mockedRespond).not.toHaveBeenCalled();
    expect(useInteractive.getState().requests["s1"]).toHaveLength(1);
  });

  it("renders nothing when no request is pending for the id", () => {
    const { container } = render(
      <AskQuestionCard sessionId="s1" requestId="missing" />,
    );
    expect(container.firstChild).toBeNull();
  });

  it("submits the selected option via respondInteractiveRequest and collapses", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: false,
        results: [{ id: "q1", selectedOptions: ["Red"] }],
      }),
    );
    expect(useInteractive.getState().requests["s1"]).toHaveLength(0);
  });

  it("collects multiple selections for a multi question without mounting extra inputs", async () => {
    useInteractive.getState().addRequest("s1", {
      requestId: "r1",
      method: "ask",
      source: "main",
      params: {
        questions: [
          {
            id: "q1",
            question: "Pick some",
            multi: true,
            options: [{ label: "Red" }, { label: "Blue" }, { label: "Green" }],
          },
        ],
      },
    });
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const inputsBefore = container.querySelectorAll("input").length;
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    fireEvent.click(screen.getByRole("button", { name: "Blue" }));
    expect(container.querySelectorAll("input")).toHaveLength(inputsBefore);
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: false,
        results: [{ id: "q1", selectedOptions: ["Red", "Blue"] }],
      }),
    );
  });

  it("renders the quiet card treatment (clipped surface, ask header tint, normal-ink prose, fill on select)", () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const root = container.firstElementChild as HTMLElement;
    expect(root.className).toContain("overflow-hidden");
    expect(root.className).toContain("bg-card");
    const header = container.querySelector(".bg-interaction-ask-surface")!;
    expect(header).toBeTruthy();
    expect(
      header.querySelector("span.text-interaction-ask-foreground")?.textContent,
    ).toBe("Agent question");
    // Question prose uses readable primary ink rather than accent ink.
    const questionEl = screen.getByText("Which color?");
    expect(questionEl.className).toContain("text-foreground");
    expect(questionEl.className).not.toContain("text-interaction-ask-foreground");
    // No option is selected yet: no `bg-interaction-ask-fill`.
    expect(container.querySelector(".bg-interaction-ask-fill")).toBeNull();
    // Selecting an option gets the ask-fill treatment without adding inputs.
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    expect(container.querySelector(".bg-interaction-ask-fill")).toBeTruthy();
    expect(container.querySelectorAll("input")).toHaveLength(2);
  });

  it("renders inline markdown in questions, descriptions, and option labels", () => {
    useInteractive.getState().addRequest("s1", {
      requestId: "r1",
      method: "ask",
      source: "main",
      params: {
        questions: [
          {
            id: "q1",
            question: "Narrow `on.push.branches` to `[main]`?",
            description: "**Note:** preserves `feature/*`\nSecond line",
            options: [{ label: "Add `merge_group` queue" }],
          },
        ],
      },
    });
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const codes = [...container.querySelectorAll("code")].map(
      (el) => el.textContent,
    );
    expect(codes).toEqual([
      "on.push.branches",
      "[main]",
      "feature/*",
      "merge_group",
    ]);
    expect(container.querySelector("strong")?.textContent).toBe("Note:");
    expect(container.querySelectorAll("br")).toHaveLength(1);
  });

  it("receives focus on mount when unanchored (Enter/Esc are live)", () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    expect(document.activeElement).toBe(container.firstChild);
  });

  it("does NOT take focus on mount with `autoFocus={false}` (a lifted child card)", () => {
    useInteractive.getState().addRequest("s1", {
      ...singleRequest,
      source: "subagent:reviewer",
    });
    const input = document.createElement("textarea");
    document.body.append(input);
    input.focus();
    const { container } = render(
      <AskQuestionCard sessionId="s1" requestId="r1" autoFocus={false} />,
    );
    expect(document.activeElement).toBe(input);
    expect(document.activeElement).not.toBe(container.firstChild);
    input.remove();
  });

  it("labels a child's ask by its RESOLVED agent name, never by the transport label", () => {
    useSubagents.getState().addSession({
      sessionId: "child1",
      parentSessionId: "s1",
      agentName: "scout",
      task: "recon the auth code",
      status: "running",
    });
    useInteractive.getState().addRequest("child1", {
      requestId: "r1",
      method: "ask",
      source: "native",
      params: {
        questions: [
          {
            id: "q1",
            question: "Which color?",
            options: [{ label: "Red" }],
          },
        ],
      },
    });
    const { container } = render(
      <AskQuestionCard sessionId="child1" requestId="r1" autoFocus={false} />,
    );
    expect(screen.getByText("scout")).toBeTruthy();
    expect(container.textContent).not.toContain("native");
    expect(screen.queryByText("Agent question")).toBeNull();
  });

  it("labels the queued placeholder of a child's ask by the resolved name too", () => {
    useSubagents.getState().addSession({
      sessionId: "child1",
      parentSessionId: "s1",
      agentName: "scout",
      task: "recon the auth code",
      status: "running",
    });
    useInteractive.getState().addRequest("child1", {
      requestId: "r1",
      method: "ask",
      source: "native",
      toolCallId: "t1",
      params: {
        questions: [
          {
            id: "q1",
            question: "Which color?",
            options: [{ label: "Red" }],
          },
        ],
      },
    });
    const { container } = render(
      <AskQuestionCard sessionId="child1" requestId="r1" autoFocus={false} />,
    );
    expect(screen.getByText("scout is asking…")).toBeTruthy();
    expect(container.textContent).not.toContain("native");
  });

  it("falls back to the generic label when the child has NO agent name (a config-less dispatch)", () => {
    useSubagents.getState().addSession({
      sessionId: "child1",
      parentSessionId: "s1",
      agentName: "",
      task: "recon the auth code",
      status: "running",
    });
    useInteractive.getState().addRequest("child1", {
      requestId: "r1",
      method: "ask",
      source: "native",
      params: {
        questions: [
          {
            id: "q1",
            question: "Which color?",
            options: [{ label: "Red" }],
          },
        ],
      },
    });
    const { container } = render(
      <AskQuestionCard sessionId="child1" requestId="r1" autoFocus={false} />,
    );
    expect(screen.getByText("Agent question")).toBeTruthy();
    expect(container.textContent).not.toContain("native");
  });

  it("falls back to a generic Agent label when no agent name resolves", () => {
    useInteractive.getState().addRequest("s1", {
      requestId: "r1",
      method: "ask",
      source: "native",
      params: {
        questions: [
          {
            id: "q1",
            question: "Which color?",
            options: [{ label: "Red" }],
          },
        ],
      },
    });
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    expect(screen.getByText("Agent question")).toBeTruthy();
    expect(container.textContent).not.toContain("native");
  });

  it("cancels with cancelled=true and empty results, and collapses", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: true,
        results: [],
      }),
    );
    expect(useInteractive.getState().requests["s1"]).toHaveLength(0);
  });

  it("sends customInput when typing directly in the inline Other row, without shifting layout or leaking preset notes", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    // Pick a preset and type a note, then switch to Other: the note input stays
    // mounted (disabled) and the stale preset note must not leak into customInput.
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    fireEvent.change(
      screen.getByPlaceholderText("Add more info (optional)..."),
      { target: { value: "stale preset note" } },
    );
    const otherInput = screen.getByPlaceholderText("Other (type your own)...");
    fireEvent.change(otherInput, { target: { value: "purple" } });
    // Still exactly 2 inputs (note stays mounted, disabled in Other-only single mode).
    expect(container.querySelectorAll("input")).toHaveLength(2);
    expect(
      (
        screen.getByPlaceholderText(
          "Using custom answer above",
        ) as HTMLInputElement
      ).disabled,
    ).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: false,
        results: [{ id: "q1", selectedOptions: [], customInput: "purple" }],
      }),
    );
  });

  it("keeps the selected preset and note input active when focus passes through the Other input", () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const redButton = screen.getByRole("button", { name: "Red" });
    fireEvent.click(redButton);
    fireEvent.focus(screen.getByPlaceholderText("Other (type your own)..."));
    expect(redButton.getAttribute("aria-pressed")).toBe("true");
    expect(
      screen
        .getByRole("button", { name: "Toggle Other option" })
        .getAttribute("aria-pressed"),
    ).toBe("false");
    expect(
      (
        screen.getByPlaceholderText(
          "Add more info (optional)...",
        ) as HTMLInputElement
      ).disabled,
    ).toBe(false);
  });

  it("sends the per-question note as a 'label - note' entry for single selection", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    fireEvent.change(
      screen.getByPlaceholderText("Add more info (optional)..."),
      {
        target: { value: "the warm one" },
      },
    );
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: false,
        results: [{ id: "q1", selectedOptions: ["Red - the warm one"] }],
      }),
    );
  });

  it("sends the per-question note via customInput when multiple options are checked in multi mode", async () => {
    useInteractive.getState().addRequest("s1", {
      requestId: "r1",
      method: "ask",
      source: "main",
      params: {
        questions: [
          {
            id: "q1",
            question: "Pick some",
            multi: true,
            options: [{ label: "Red" }, { label: "Blue" }],
          },
        ],
      },
    });
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    fireEvent.click(screen.getByRole("button", { name: "Blue" }));
    fireEvent.change(
      screen.getByPlaceholderText("Add more info (optional)..."),
      {
        target: { value: "keep it minimal" },
      },
    );
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: false,
        results: [
          {
            id: "q1",
            selectedOptions: ["Red", "Blue"],
            customInput: "keep it minimal",
          },
        ],
      }),
    );
  });

  it("renders a Recommended badge pill on the recommended option", () => {
    useInteractive.getState().addRequest("s1", {
      requestId: "r1",
      method: "ask",
      source: "main",
      params: {
        questions: [
          {
            id: "q1",
            question: "Which color?",
            recommended: 0,
            options: [{ label: "Red" }, { label: "Blue" }],
          },
        ],
      },
    });
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const redButton = screen.getByRole("button", { name: /Red/ });
    expect(redButton.textContent).toContain("Recommended");
    expect(screen.getByText("Recommended")).toBeTruthy();
  });

  it("steps through multi-question asks one at a time, keeps per-question notes, and shows early Submit once all steps are answered", async () => {
    useInteractive.getState().addRequest("s1", twoQuestionRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);

    // Step 1: only Q1 is visible; no duplicate Review wall; Cancel + Next only.
    expect(screen.getByText("Which color?")).toBeTruthy();
    expect(screen.queryByText("Which shape?")).toBeNull();
    expect(screen.queryByText("Review")).toBeNull();
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Submit" })).toBeNull();
    expect(screen.getByRole("button", { name: "Next" })).toBeTruthy();

    // Selecting an option stays on Q1 (no auto-advance) so user can add a note.
    fireEvent.click(screen.getByRole("button", { name: "Blue" }));
    expect(screen.getByText("Which color?")).toBeTruthy();
    fireEvent.change(
      screen.getByPlaceholderText("Add more info (optional)..."),
      { target: { value: "navy shade" } },
    );

    // Step forward to Q2.
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByText("Which shape?")).toBeTruthy();
    expect(screen.queryByText("Which color?")).toBeNull();
    expect(screen.getByRole("button", { name: "Back" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Next" })).toBeNull();
    // Q2 has its own clean note input.
    expect(
      (
        screen.getByPlaceholderText(
          "Add more info (optional)...",
        ) as HTMLInputElement
      ).value,
    ).toBe("");
    // Submit is disabled until Q2 is answered.
    expect(
      (screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);

    // Answer Q2.
    fireEvent.click(screen.getByRole("button", { name: "Circle" }));
    expect(
      (screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);

    // Navigate back to Q1 via step pill: Q1's note is intact AND Submit is now
    // available early alongside Next because all questions are answered.
    fireEvent.click(screen.getByRole("button", { name: "Question 1 (answered)" }));
    expect(screen.getByText("Which color?")).toBeTruthy();
    expect(
      (
        screen.getByPlaceholderText(
          "Add more info (optional)...",
        ) as HTMLInputElement
      ).value,
    ).toBe("navy shade");
    expect(screen.getByRole("button", { name: "Next" })).toBeTruthy();
    const earlySubmit = screen.getByRole("button", {
      name: "Submit",
    }) as HTMLButtonElement;
    expect(earlySubmit.disabled).toBe(false);

    fireEvent.click(earlySubmit);
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: false,
        results: [
          { id: "q1", selectedOptions: ["Blue - navy shade"] },
          { id: "q2", selectedOptions: ["Circle"] },
        ],
      }),
    );
  });

  it("advances with Enter on an answered earlier step and submits with Enter once all steps are answered", async () => {
    useInteractive.getState().addRequest("s1", twoQuestionRequest);
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const card = container.firstElementChild as HTMLElement;

    // Answer Q1 and press Enter -> advances to Q2 instead of submitting.
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    fireEvent.keyDown(card, { key: "Enter" });
    expect(screen.getByText("Which shape?")).toBeTruthy();
    expect(mockedRespond).not.toHaveBeenCalled();

    // Answer Q2 and press Enter -> submits both answers.
    fireEvent.click(screen.getByRole("button", { name: "Square" }));
    fireEvent.keyDown(card, { key: "Enter" });
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: false,
        results: [
          { id: "q1", selectedOptions: ["Red"] },
          { id: "q2", selectedOptions: ["Square"] },
        ],
      }),
    );
  });

  it("keeps focus inside the card when Next or Back unmounts on step transition so Esc/Enter stay live", () => {
    useInteractive.getState().addRequest("s1", twoQuestionRequest);
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const card = container.firstElementChild as HTMLElement;

    const nextBtn = screen.getByRole("button", { name: "Next" });
    nextBtn.focus();
    fireEvent.click(nextBtn);
    // Next unmounted on step 2 -> focus stays inside the card (not lost to body).
    expect(card.contains(document.activeElement)).toBe(true);

    const backBtn = screen.getByRole("button", { name: "Back" });
    backBtn.focus();
    fireEvent.click(backBtn);
    // Back unmounted on step 1 -> focus stays inside the card.
    expect(card.contains(document.activeElement)).toBe(true);
  });

  it("keeps focus inside the card when Enter advances to a step with fewer options so Esc stays live", async () => {
    useInteractive.getState().addRequest("s1", {
      requestId: "r1",
      method: "ask",
      source: "main",
      params: {
        questions: [
          {
            id: "q1",
            question: "Which color?",
            options: [
              { label: "Red" },
              { label: "Blue" },
              { label: "Green" },
              { label: "Yellow" },
            ],
          },
          {
            id: "q2",
            question: "Which shape?",
            options: [{ label: "Square" }, { label: "Circle" }],
          },
        ],
      },
    });
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const card = container.firstElementChild as HTMLElement;

    const fourthOption = screen.getByRole("button", { name: "Yellow" });
    fireEvent.click(fourthOption);
    fourthOption.focus();
    fireEvent.keyDown(fourthOption, { key: "Enter" });

    expect(screen.getByText("Which shape?")).toBeTruthy();
    expect(card.contains(document.activeElement)).toBe(true);

    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: true,
        results: [],
      }),
    );
  });

  it("preserves the optional note alongside Other text when multi mode has no preset checked", async () => {
    useInteractive.getState().addRequest("s1", {
      requestId: "r1",
      method: "ask",
      source: "main",
      params: {
        questions: [
          {
            id: "q1",
            question: "Pick some",
            multi: true,
            options: [{ label: "Red" }, { label: "Blue" }],
          },
        ],
      },
    });
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    fireEvent.change(screen.getByPlaceholderText("Other (type your own)..."), {
      target: { value: "Purple" },
    });
    fireEvent.change(
      screen.getByPlaceholderText("Add more info (optional)..."),
      { target: { value: "muted shade" } },
    );
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    await waitFor(() =>
      expect(mockedRespond).toHaveBeenCalledWith("s1", "r1", {
        cancelled: false,
        results: [
          {
            id: "q1",
            selectedOptions: [],
            customInput: "Purple — muted shade",
          },
        ],
      }),
    );
  });

  it("does not trigger scrollIntoView when an option is selected", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    await new Promise((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(resolve)),
    );
    expect(Element.prototype.scrollIntoView).not.toHaveBeenCalled();
  });

  it("does not trigger scrollIntoView when focusing or typing in 'Other (type your own)'", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    const otherInput = screen.getByPlaceholderText("Other (type your own)...");
    fireEvent.focus(otherInput);
    fireEvent.change(otherInput, { target: { value: "purple" } });
    await new Promise((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(resolve)),
    );
    expect(Element.prototype.scrollIntoView).not.toHaveBeenCalled();
  });

  it("does not trigger scrollIntoView when typing into the note input", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    const noteInput = screen.getByPlaceholderText(
      "Add more info (optional)...",
    );
    fireEvent.change(noteInput, { target: { value: "some note" } });

    await new Promise((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(resolve)),
    );
    expect(Element.prototype.scrollIntoView).not.toHaveBeenCalled();
  });

  it("announces a failed submit through role=\"alert\" with the pre-migration classes", async () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    mockedRespond.mockRejectedValueOnce("ask-response failed");
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    fireEvent.click(screen.getByRole("button", { name: "Red" }));
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("ask-response failed");
    expect(alert.getAttribute("class")).toBe(
      "text-ui-sm text-destructive px-3 pb-2",
    );
    expect(useInteractive.getState().requests["s1"]).toHaveLength(1);
  });

  it("renders no alert region while nothing has failed", () => {
    useInteractive.getState().addRequest("s1", singleRequest);
    render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("isAskRowRenderable", () => {
  const request = (params: Record<string, unknown>): InteractiveRequestData => ({
    requestId: "r1",
    method: "ask",
    source: "main",
    toolCallId: "call_ask",
    params,
  });

  it("is true for a request carrying at least one question", () => {
    expect(isAskRowRenderable(request({ questions: singleRequest.params.questions }))).toBe(
      true,
    );
  });

  it("is false for a request with `questions: []` — the card renders nothing", () => {
    expect(isAskRowRenderable(request({ questions: [] }))).toBe(false);
  });

  it("is false for a request whose params carry no `questions` at all", () => {
    expect(isAskRowRenderable(request({}))).toBe(false);
  });

  it("is false for `undefined` — the dismissed request the anchor still points at", () => {
    expect(isAskRowRenderable(undefined)).toBe(false);
  });

  it("agrees with the card: a request it calls unrenderable renders no DOM", () => {
    useInteractive.getState().addRequest("s1", request({ questions: [] }));
    const { container } = render(<AskQuestionCard sessionId="s1" requestId="r1" />);
    expect(isAskRowRenderable(useInteractive.getState().requests["s1"]?.[0])).toBe(false);
    expect(container.firstChild).toBeNull();
  });
});
