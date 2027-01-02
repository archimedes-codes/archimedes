import { describe, expect, it } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import ToolCallCard from "./ToolCallCard";
import WorkingGroupCard from "./WorkingGroupCard";
import ChangesGroupCard from "./ChangesGroupCard";
import { applySessionUpdate, applySessionUpdateBatch } from "../lib/transcript/reducer";

describe("streaming tool-call rendering", () => {
  it("tracks and clears streamingArgs in both single and batch reducers", () => {
    const start = applySessionUpdate(
      [],
      {
        sessionUpdate: "tool_call",
        toolCallId: "tc-1",
        title: "write",
        status: "in_progress",
        rawInput: {},
      },
      100,
    );
    const streaming = applySessionUpdate(
      start,
      {
        sessionUpdate: "tool_call_update",
        toolCallId: "tc-1",
        rawInput: { path: "src/app.ts", content: "a\nb\nc" },
        streamingArgs: { bytes: 42, lines: 3 },
      },
      110,
    );
    expect(streaming[0]).toMatchObject({
      kind: "tool-call",
      streamingArgs: { bytes: 42, lines: 3 },
    });

    const settled = applySessionUpdate(
      streaming,
      {
        sessionUpdate: "tool_call_update",
        toolCallId: "tc-1",
        rawInput: { path: "src/app.ts", content: "a\nb\nc" },
        status: "in_progress",
      },
      120,
    );
    expect(settled[0]).toMatchObject({
      kind: "tool-call",
      streamingArgs: undefined,
    });

    const batched = applySessionUpdateBatch(
      [],
      [
        {
          sessionUpdate: "tool_call",
          toolCallId: "tc-2",
          title: "codemode",
          status: "in_progress",
          rawInput: {},
        },
        {
          sessionUpdate: "tool_call_update",
          toolCallId: "tc-2",
          rawInput: { code: "return 1;\n" },
          streamingArgs: { bytes: 30, lines: 2 },
        },
      ],
      200,
    );
    expect(batched[0]).toMatchObject({
      kind: "tool-call",
      streamingArgs: { bytes: 30, lines: 2 },
    });
  });

  it("renders live line count on a streaming write card and shows live diff when expanded", () => {
    render(
      <ToolCallCard
        title="write"
        status="pending"
        rawInput={{ path: "src/foo.ts", content: "const a = 1;\nconst b = 2;" }}
        streamingArgs={{ bytes: 64, lines: 142 }}
      />,
    );
    expect(screen.getByText("Writing")).toBeTruthy();
    expect(screen.getByText("foo.ts")).toBeTruthy();
    expect(screen.getByText("142 lines")).toBeTruthy();

    fireEvent.click(screen.getByTestId("tool-call-toggle"));
    expect(screen.getByText(/const a = 1;/)).toBeTruthy();
  });

  it("renders live +A -R diff counts on a streaming edit card", () => {
    const { container } = render(
      <ToolCallCard
        title="edit"
        status="pending"
        rawInput={{ path: "src/bar.rs", old_text: "a\nb", new_text: "x\ny\nz" }}
        streamingArgs={{ bytes: 72, addedLines: 3, removedLines: 2 }}
      />,
    );
    expect(screen.getByText("Editing")).toBeTruthy();
    expect(container.textContent).toContain("+3");
    expect(container.textContent).toContain("-2");
  });

  it("renders live expanded content for streaming write_artifact and streaming placeholder for bash", () => {
    const { rerender } = render(
      <ToolCallCard
        title="write_artifact"
        status="pending"
        rawInput={{ key: "spec", content: "# Draft Spec\nLine 2" }}
        streamingArgs={{ bytes: 45, lines: 2 }}
      />,
    );
    expect(screen.getByText("2 lines")).toBeTruthy();
    fireEvent.click(screen.getByTestId("tool-call-toggle"));
    expect(screen.getByText(/# Draft Spec/)).toBeTruthy();

    rerender(
      <ToolCallCard
        title="bash"
        status="pending"
        rawInput={{ command: "cargo test --workspace" }}
        streamingArgs={{ bytes: 38, lines: 1 }}
      />,
    );
    expect(screen.getByText("Streaming arguments…")).toBeTruthy();
  });

  it("surfaces live streaming progress inside WorkingGroupCard and ChangesGroupCard", () => {
    const { unmount } = render(
      <WorkingGroupCard
        messages={[
          {
            kind: "tool-call",
            id: "1",
            title: "read",
            status: "completed",
            rawInput: { path: "src/a.ts" },
            at: 100,
          },
          {
            kind: "tool-call",
            id: "2",
            title: "write",
            status: "pending",
            rawInput: { path: "src/b.ts", content: "x\ny" },
            streamingArgs: { bytes: 50, lines: 84 },
            at: 200,
          },
        ]}
      />,
    );
    expect(screen.getByText(/b\.ts · 84 lines/)).toBeTruthy();
    unmount();

    const { container } = render(
      <ChangesGroupCard
        messages={[
          {
            kind: "tool-call",
            id: "w1",
            title: "write",
            status: "pending",
            rawInput: { path: "src/a.ts", content: "x\ny" },
            streamingArgs: { bytes: 50, lines: 40 },
            at: 100,
          },
          {
            kind: "tool-call",
            id: "e1",
            title: "edit",
            status: "pending",
            rawInput: { path: "src/b.ts" },
            streamingArgs: { bytes: 60, addedLines: 12, removedLines: 3 },
            at: 200,
          },
        ]}
      />,
    );
    expect(container.textContent).toContain("+52");
    expect(container.textContent).toContain("-3");
  });
});
