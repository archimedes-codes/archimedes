import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render } from "@testing-library/react";
import AskQuestionCard from "./AskQuestionCard";
import { useInteractive } from "../store/interactive";

// Mock the Tauri IPC layer; everything else (stores) is the real code.
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    respondInteractiveRequest: vi.fn().mockResolvedValue(undefined),
  };
});

/**
 * React 19's two dev-mode list-key warnings. The first is the one observed in
 * the dev console during a live `ask`:
 *
 *   Each child in a list should have a unique "key" prop. … Check the render
 *   method of `AskQuestionCard`.
 */
const KEY_WARNING = /unique "key" prop|with the same key/;

/**
 * Legacy recorded payload shape: 5 questions with NO `id` and options as bare
 * strings rather than `{ label }` objects. Every list (step pills and options)
 * must stay position-keyed and bare-string options must render their text.
 */
const LIVE_ASK_QUESTIONS = Array.from({ length: 5 }, (_, q) => ({
  question: [
    "What kind of dog suits us?",
    "How much history do you want?",
    "Any controversial breeds?",
    "Tricks expected?",
    "Naming style?",
  ][q]!,
  options: [
    "Herding — whip-smart, needs a job (Border Collie, Australian Shepherd)",
    "Retrieving — friendly, eager, water-loving (Labrador, Golden, Chesapeake)",
    "Sighthound — quiet, sleek, surprisingly lazy (Greyhound, Whippet, Vizsla)",
    "Spitz — independent, dramatic, cat-like (Husky, Shiba, Samoyed)",
  ],
}));

/**
 * A well-formed payload that repeats a label inside ONE question — the shape
 * that breaks any label-derived key.
 */
const REPEATED_LABEL_QUESTIONS = [
  {
    id: "q1",
    question: "Which of these are fruits?",
    multi: true,
    options: [{ label: "Apple" }, { label: "Apple" }, { label: "Leek" }],
  },
];

/** Add `questions` as a pending `ask` and render the card. */
function renderCard(questions: unknown[]) {
  useInteractive.getState().addRequest("s1", {
    requestId: "r1",
    method: "ask",
    source: "main",
    params: { questions },
  });
  return render(<AskQuestionCard sessionId="s1" requestId="r1" />);
}

function consoleErrors(spy: { mock: { calls: unknown[][] } }): string[] {
  return spy.mock.calls.map((call) => call.map(String).join(" "));
}

function keyWarnings(spy: { mock: { calls: unknown[][] } }): string[] {
  return consoleErrors(spy).filter((e) => KEY_WARNING.test(e));
}

let consoleError: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
  useInteractive.getState().dismissSession("s1");
  consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  consoleError.mockRestore();
});

describe("AskQuestionCard list keys", () => {
  it("gives every list a key for the legacy id-less bare-string payload and keeps drafts independent per step", () => {
    const { getByRole, getByText } = renderCard(LIVE_ASK_QUESTIONS);
    // All 5 step pills rendered, and bare-string options show their text.
    for (let i = 1; i <= 5; i += 1) {
      expect(getByRole("button", { name: `Question ${i}` })).toBeTruthy();
    }
    expect(getByText("What kind of dog suits us?")).toBeTruthy();
    const herding = getByRole("button", { name: /^Herding/ });
    fireEvent.click(herding);
    // Question 1 is marked answered while Question 2 stays unanswered (drafts
    // keyed per position when `id` is missing, never colliding under `undefined`).
    expect(getByRole("button", { name: "Question 1 (answered)" })).toBeTruthy();
    expect(getByRole("button", { name: "Question 2" })).toBeTruthy();
    fireEvent.click(getByRole("button", { name: "Question 2" }));
    expect(getByText("How much history do you want?")).toBeTruthy();
    expect(keyWarnings(consoleError)).toEqual([]);
  });

  it("keys options so a repeated label within one question cannot collide", () => {
    const { getAllByRole, getByRole } = renderCard(REPEATED_LABEL_QUESTIONS);
    expect(getAllByRole("button", { name: /^Apple/ })).toHaveLength(2);
    expect(getByRole("button", { name: /^Leek/ })).toBeTruthy();
    expect(keyWarnings(consoleError)).toEqual([]);
  });

  it("stays warning-free across selection re-renders without mounting extra inputs", () => {
    const { container, getAllByRole } = renderCard(REPEATED_LABEL_QUESTIONS);
    fireEvent.click(getAllByRole("button", { name: /^Apple/ })[0]!);
    fireEvent.click(getAllByRole("button", { name: /^Leek/ })[0]!);
    // Always 2 fixed inputs: inline Other + always-visible note (no per-option input).
    expect(container.querySelectorAll("input")).toHaveLength(2);
    expect(keyWarnings(consoleError)).toEqual([]);
  });
});
