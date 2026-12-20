import { render, screen, fireEvent, act } from "@testing-library/react";
import { describe, it, expect, vi, beforeAll, afterEach } from "vitest";
import { Reasoning, ReasoningTrigger, ReasoningContent, useReasoning, shouldAutoCollapseReasoning, resolveReasoningStreamingSummary } from "./Reasoning";

// Stub matchMedia for Radix
beforeAll(() => {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: vi.fn().mockImplementation((query) => ({
      matches: false,
      media: query,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })),
  });
});

afterEach(() => {
  vi.useRealTimers();
});

function Probe() {
  const { shouldRenderContent } = useReasoning();
  return <span data-testid="probe">{String(shouldRenderContent)}</span>;
}

describe("Reasoning component", () => {
  it("collapsed by default", () => {
    render(
      <Reasoning isStreaming={false}>
        <ReasoningTrigger />
        <ReasoningContent>body</ReasoningContent>
      </Reasoning>
    );
    expect(screen.getByText("Thought")).toBeDefined();
    expect(screen.getByText("a few seconds")).toBeDefined();
    expect(screen.queryByText("body")).toBeNull();
  });

  it("paints the settled row with the row token family, and the streaming one with the shimmer", () => {
    // ADR 0062: the `Thought` row is one of the three `TRANSCRIPT_ROW`
    // consumers, so its glyph takes `text-row-icon` and its settled verb takes
    // `text-row-verb` — while the streaming variant keeps `animated-gradient-
    // text` and NO verb colour, exactly like the tool rows. Checking both rows
    // of the pair per render is what stops a repaint that colours the streaming
    // label, or that forgets the verb and leaves only the glyph.
    // Rendered one at a time and unmounted in between, so the queries are bound
    // to one tree: `screen` would be ambiguous with both mounted, and RTL's
    // auto-cleanup only runs BETWEEN tests, not mid-test.
    const settled = render(
      <Reasoning isStreaming={false} duration={5}>
        <ReasoningTrigger />
      </Reasoning>,
    );
    const trigger = settled.getByTestId("reasoning-trigger");
    expect(trigger.querySelector(".text-row-icon")).not.toBeNull();
    expect(settled.getByText("Thought").className).toContain("text-row-verb");
    // The separator and the duration are de-emphasis TEXT, not row decoration:
    // they must keep the foreground utility so the verb stays the only cyan word.
    expect(settled.getByText("·").className).toContain("text-foreground-subtlest");
    expect(settled.getByText("5 seconds").className).toContain("text-foreground-subtlest");
    settled.unmount();

    const streaming = render(
      <Reasoning isStreaming={true}>
        <ReasoningTrigger />
      </Reasoning>,
    );
    const streamingTrigger = streaming.getByTestId("reasoning-trigger");
    // The glyph is row decoration in BOTH states — it is the verb that waits.
    expect(streamingTrigger.querySelector(".text-row-icon")).not.toBeNull();
    expect(streamingTrigger.querySelector(".animated-gradient-text")).not.toBeNull();
    expect(streamingTrigger.querySelector(".text-row-verb")).toBeNull();
  });

  it("streaming label shows Thinking", () => {
    render(
      <Reasoning isStreaming={true}>
        <ReasoningTrigger />
      </Reasoning>
    );
    const trigger = screen.getByTestId("reasoning-trigger");
    expect(trigger.querySelector(".animated-gradient-text")).toBeDefined();
    expect(screen.getByText("Thinking")).toBeDefined();
  });

  it("live summary shows last non-empty line", () => {
    render(
      <Reasoning isStreaming={true}>
        {/* A JS expression, NOT a JSX string attribute: in a string
            attribute `\n` is a literal backslash-n (the split would be a
            no-op), so the escapes only process inside an expression.
            The trailing blank lines cover the trailing-blank-lines case. */}
        <ReasoningTrigger streamingText={"line one\n\nline two\n\n"} />
      </Reasoning>
    );
    const trigger = screen.getByTestId("reasoning-trigger");
    expect(trigger.textContent).toContain("line two");
    // Only the LAST non-empty line shows — the earlier one does not.
    expect(trigger.textContent).not.toContain("line one");
  });

  it("expand shows content", () => {
    render(
      <Reasoning isStreaming={false}>
        <ReasoningTrigger />
        <ReasoningContent>body</ReasoningContent>
      </Reasoning>
    );
    fireEvent.click(screen.getByTestId("reasoning-trigger"));
    expect(screen.getByText("body")).toBeDefined();
  });

  it("delayed content unmount", () => {
    vi.useFakeTimers();
    render(
      <Reasoning isStreaming={false}>
        <ReasoningTrigger />
        <ReasoningContent>body</ReasoningContent>
        <Probe />
      </Reasoning>
    );
    fireEvent.click(screen.getByTestId("reasoning-trigger"));
    expect(screen.getByTestId("probe").textContent).toBe("true");
    fireEvent.click(screen.getByTestId("reasoning-trigger"));
    expect(screen.getByTestId("probe").textContent).toBe("true");
    act(() => vi.advanceTimersByTime(300));
    expect(screen.getByTestId("probe").textContent).toBe("false");
  });

  it("shouldAutoCollapseReasoning logic", () => {
    expect(shouldAutoCollapseReasoning({ autoCollapseKey: "b", previousAutoCollapseKey: "a", userInteracted: false })).toBe(true);
    expect(shouldAutoCollapseReasoning({ autoCollapseKey: "b", previousAutoCollapseKey: "a", userInteracted: true })).toBe(false);
    expect(shouldAutoCollapseReasoning({ autoCollapseKey: null, previousAutoCollapseKey: "a", userInteracted: false })).toBe(false);
  });

  it("auto-collapse integration", () => {
    vi.useFakeTimers();
    const { rerender } = render(
      <Reasoning defaultOpen isStreaming={true} autoCollapseKey={null}>
        <ReasoningTrigger />
        <ReasoningContent>body</ReasoningContent>
        <Probe />
      </Reasoning>
    );

    expect(screen.getByTestId("probe").textContent).toBe("true");

    rerender(
      <Reasoning defaultOpen isStreaming={false} autoCollapseKey="complete">
        <ReasoningTrigger />
        <ReasoningContent>body</ReasoningContent>
        <Probe />
      </Reasoning>
    );

    act(() => vi.advanceTimersByTime(300));
    expect(screen.getByTestId("probe").textContent).toBe("false");
  });

  it("duration updates and freezes", () => {
    vi.useFakeTimers();
    const { rerender } = render(
      <Reasoning isStreaming={true} defaultOpen>
        <ReasoningTrigger />
      </Reasoning>
    );
    // Clicked trigger isn't strictly needed if defaultOpen is true
    expect(screen.getByText("1 seconds")).toBeDefined();
    act(() => vi.advanceTimersByTime(2000));
    expect(screen.getByText("2 seconds")).toBeDefined();

    rerender(
      <Reasoning isStreaming={false} defaultOpen>
        <ReasoningTrigger />
      </Reasoning>
    );

    act(() => vi.advanceTimersByTime(5000));
    expect(screen.getByText("2 seconds")).toBeDefined();
    expect(screen.queryByText("3 seconds")).toBeNull();
  });

  // A thinking body is PLAIN TEXT on purpose (`Reasoning.tsx` documents the
  // markdown-per-chunk perf bug), so a URL in it was inert. It is linkified
  // only once the run SETTLES: the scan would otherwise re-run over the whole
  // growing text on every streamed chunk.
  it("linkifies the body only after the thought settles", () => {
    const body = "see https://x.test/a now";
    const { rerender } = render(
      <Reasoning defaultOpen isStreaming={true} autoCollapseKey={null}>
        <ReasoningTrigger />
        <ReasoningContent>{body}</ReasoningContent>
      </Reasoning>,
    );

    // Streaming: the URL is there as text, but no anchor exists to click.
    const streaming = screen.getByTestId("reasoning-content");
    expect(streaming.textContent).toContain("https://x.test/a");
    expect(streaming.querySelectorAll("a")).toHaveLength(0);

    rerender(
      <Reasoning defaultOpen isStreaming={false} autoCollapseKey={null}>
        <ReasoningTrigger />
        <ReasoningContent>{body}</ReasoningContent>
      </Reasoning>,
    );

    // Settled: exactly ONE anchor for that URL.
    const settled = screen.getByTestId("reasoning-content");
    const anchors = settled.querySelectorAll("a");
    expect(anchors).toHaveLength(1);
    expect(anchors[0].getAttribute("href")).toBe("https://x.test/a");
    expect(anchors[0].textContent).toBe("https://x.test/a");
    // Still plain text around it — no markdown was introduced.
    expect(settled.textContent).toBe("see https://x.test/a now");
  });
});

describe("resolveReasoningStreamingSummary", () => {
  it("returns null for empty / whitespace-only input", () => {
    expect(resolveReasoningStreamingSummary("")).toBeNull();
    expect(resolveReasoningStreamingSummary("   ")).toBeNull();
    expect(resolveReasoningStreamingSummary(" \n  \n ")).toBeNull();
  });

  it("extracts the last non-empty line (trimmed)", () => {
    expect(resolveReasoningStreamingSummary("only line")).toEqual({
      key: expect.any(String),
      text: "only line",
    });
    const cases: Array<[string, string]> = [
      ["a\nb", "b"],
      ["a\n\nb\n\n", "b"],
      ["  spaced  ", "spaced"],
    ];
    for (const [input, expected] of cases) {
      const result = resolveReasoningStreamingSummary(input);
      expect(result).not.toBeNull();
      expect(result?.text).toBe(expected);
    }
  });

  it("treats CRLF line endings the same as LF", () => {
    const cases: Array<[string, string]> = [
      ["a\r\nb", "b"],
      ["a\r\n\r\nb\r\n", "b"],
    ];
    for (const [input, expected] of cases) {
      const result = resolveReasoningStreamingSummary(input);
      expect(result).not.toBeNull();
      expect(result?.text).toBe(expected);
    }
  });

  it("key is stable while the last line grows and changes when a new line starts", () => {
    const growing = resolveReasoningStreamingSummary("line one\nsecond");
    const grown = resolveReasoningStreamingSummary(
      "line one\nsecond (growing)",
    );
    expect(growing).not.toBeNull();
    expect(grown).not.toBeNull();
    if (!growing || !grown) return;
    expect(grown.key).toBe(growing.key);
    const next = resolveReasoningStreamingSummary(
      "line one\nsecond (growing)\nthird",
    );
    expect(next).not.toBeNull();
    if (!next) return;
    expect(next.key).not.toBe(grown.key);
    expect(next.text).toBe("third");
  });

  it("is O(last line), not O(whole text) — the summary runs on every render of the streaming trigger while the thinking text grows unboundedly", () => {
    const line = "x".repeat(1000);
    const small = `a\nb\n${line}`; // ~1KB
    const big = `${"y\n".repeat(500_000)}${line}`; // ~1MB, SAME last line

    // Deterministic algorithmic check instead of wall-clock timing (which flaked
    // under full-suite load and GC pauses): an O(last line) backwards scan must
    // neither split/replace the whole string nor touch the 1MB prefix via charCodeAt.
    const splitSpy = vi.spyOn(String.prototype, "split");
    const replaceSpy = vi.spyOn(String.prototype, "replace");
    const charCodeSpy = vi.spyOn(String.prototype, "charCodeAt");
    let smallRes: ReturnType<typeof resolveReasoningStreamingSummary>;
    let bigRes: ReturnType<typeof resolveReasoningStreamingSummary>;
    let smallCalls = 0;
    let bigCalls = 0;
    let splitCalls = 0;
    let replaceCalls = 0;
    try {
      smallRes = resolveReasoningStreamingSummary(small);
      smallCalls = charCodeSpy.mock.calls.length;

      charCodeSpy.mockClear();
      bigRes = resolveReasoningStreamingSummary(big);
      bigCalls = charCodeSpy.mock.calls.length;
      splitCalls = splitSpy.mock.calls.length;
      replaceCalls = replaceSpy.mock.calls.length;
    } finally {
      splitSpy.mockRestore();
      replaceSpy.mockRestore();
      charCodeSpy.mockRestore();
    }

    expect(smallRes).toEqual({ key: "4", text: line });
    expect(bigRes).toEqual({ key: String(1_000_000), text: line });
    expect(splitCalls).toBe(0);
    expect(replaceCalls).toBe(0);
    // Same last line → exact same character-scan work regardless of prefix size.
    expect(bigCalls).toBe(smallCalls);
    expect(bigCalls).toBeLessThan(5_000);
  });
});
