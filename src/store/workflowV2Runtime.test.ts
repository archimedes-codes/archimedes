import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { useSessions } from "./sessions";
import { runFollowUpPullNext } from "./workflowV2Runtime";
import { advanceWorkflowChainOnSettle } from "./workflowChain";
import { resetStores } from "../test/resetStores";

const mockedInvoke = vi.mocked(invoke);

beforeEach(() => {
  resetStores();
  mockedInvoke.mockReset();
});

describe("workflowV2Runtime / workflowChain IPC error rendering", () => {
  it("runFollowUpPullNext formats structured IPC rejections via describeIpcError (never [object Object])", async () => {
    mockedInvoke.mockRejectedValueOnce({
      kind: "database",
      message: "loop queue table is locked",
    });

    await runFollowUpPullNext({
      spacePath: "/w/alpha",
      actionId: "act-1",
      originSessionId: "ses-1",
      originTaskId: "tsk-1",
      costDeltaUsd: null,
      launchPulledTask: vi.fn(),
    });

    const messages = useSessions.getState().messages["ses-1"] ?? [];
    const text = messages
      .filter((m): m is Extract<typeof m, { text: string }> => "text" in m)
      .map((m) => m.text)
      .join("\n");
    expect(text).toContain("loop queue table is locked");
    expect(text).not.toContain("[object Object]");
  });

  it("advanceWorkflowChainOnSettle formats structured launch rejections via describeIpcError (never [object Object])", async () => {
    mockedInvoke.mockImplementation(async (cmd) => {
      if (cmd === "workflow_advance_advice") {
        return {
          advance: true,
          stop: null,
          reason: "advanced",
          alreadyLaunched: false,
          taskId: "tsk-1",
          spacePath: "/w/alpha",
          destination: {
            spacePath: "/w/alpha",
            slug: "implement",
            label: "Implement",
            sortOrder: 1,
            onEnter: "none",
            onEnterSkill: null,
            nextSlugs: null,
            auto: false,
            promptPrefix: null,
          },
          startsNothing: false,
          sessionMode: "new",
          followUpActionId: null,
          maxSteps: 20,
          ceilingUsd: null,
        };
      }
      return null;
    });

    const launch = vi.fn().mockRejectedValueOnce({
      kind: "remote_read_only",
      message: "start_task_session is not available on a remote target",
    });

    await advanceWorkflowChainOnSettle({
      spacePath: "/w/alpha",
      task: {
        id: "tsk-1",
        spacePath: "/w/alpha",
        number: 1,
        title: "Card 1",
        body: null,
        specPath: null,
        stageSlug: "research",
        sortOrder: 0,
        createdAt: 1,
        updatedAt: 1,
        archived: false,
        tags: "",
      },
      sessionId: "ses-2",
      reason: "end_turn",
      launchedSlug: "research",
      costBeforeTurnUsd: null,
      launch,
      launchPulledTask: vi.fn(),
    });

    // `finishLink` is dispatched fire-and-forget from `advanceWorkflowChainOnSettle`.
    await vi.waitFor(() => {
      const messages = useSessions.getState().messages["ses-2"] ?? [];
      const text = messages
        .filter((m): m is Extract<typeof m, { text: string }> => "text" in m)
        .map((m) => m.text)
        .join("\n");
      expect(text).toContain("start_task_session is not available on a remote target");
      expect(text).not.toContain("[object Object]");
    });
  });
});
