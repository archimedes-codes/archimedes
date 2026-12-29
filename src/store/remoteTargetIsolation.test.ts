import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    chatListSessions: vi.fn(),
    chatStartSession: vi.fn(),
    createStage: vi.fn(),
    deleteStage: vi.fn(),
    getBoard: vi.fn(),
    getWorkflowGraph: vi.fn(),
    listModels: vi.fn(),
    listAgentDefinitionsForSpace: vi.fn(),
    listSkills: vi.fn(),
    listRemoteTaskSessions: vi.fn(),
    listSessions: vi.fn(),
    listSpaces: vi.fn(),
    loadHistory: vi.fn(),
    moveTask: vi.fn(),
    releaseWorkflowLoopPick: vi.fn(),
    remoteConnect: vi.fn(),
    remoteDisconnect: vi.fn(),
    remoteGetActiveTarget: vi.fn(),
    remoteListTargets: vi.fn(),
    renameStage: vi.fn(),
    reorderSessions: vi.fn(),
    reorderSpaces: vi.fn(),
    reorderStages: vi.fn(),
    replaceWorkflowGraph: vi.fn(),
    sendPrompt: vi.fn(),
    sessionRecency: vi.fn(),
    setAutoGuards: vi.fn(),
    setBoardStrict: vi.fn(),
    setSpaceTrusted: vi.fn(),
    setStageAuto: vi.fn(),
    setStageNext: vi.fn(),
    setStagePosition: vi.fn(),
    setStagePromptPrefix: vi.fn(),
    setStageSkill: vi.fn(),
    startSession: vi.fn(),
    startTaskSession: vi.fn(),
    stepWorkflowLoop: vi.fn(),
    taskNumbers: vi.fn(),
    workflowAdvanceAdvice: vi.fn(),
    workflowRunClose: vi.fn(),
  };
});

import {
  chatListSessions,
  chatStartSession,
  createStage,
  deleteStage,
  getBoard,
  getWorkflowGraph,
  listAgentDefinitionsForSpace,
  listModels,
  listSkills,
  listRemoteTaskSessions,
  listSessions,
  listSpaces,
  loadHistory,
  moveTask,
  releaseWorkflowLoopPick,
  remoteConnect,
  remoteDisconnect,
  remoteGetActiveTarget,
  remoteListTargets,
  renameStage,
  reorderSessions as reorderSessionsCommand,
  reorderSpaces as reorderSpacesCommand,
  reorderStages,
  replaceWorkflowGraph,
  sendPrompt,
  sessionRecency,
  setAutoGuards,
  setBoardStrict,
  setSpaceTrusted as setSpaceTrustedCommand,
  setStageAuto,
  setStageNext,
  setStagePosition,
  setStagePromptPrefix,
  setStageSkill,
  startSession,
  startTaskSession,
  stepWorkflowLoop,
  taskNumbers,
  workflowAdvanceAdvice,
  workflowRunClose,
  type ChatSessionRecord,
  type HistoryPage,
  type ModelDto,
  type MoveTaskOutcome,
  type RemoteTargetSummary,
  type SessionInfo,
  type StageDto,
  type StageWithTasks,
  type TaskRow,
  type WorkflowGraphDto,
  type WorkflowLoopRunDto,
} from "../lib/tauri";
import type { WorkflowDocument } from "../lib/workflowFile";
import { applyWorkflowToSpace } from "./workflows";
import { resetStores } from "../test/resetStores";
import { resetChatAsyncState, useChat } from "./chat";
import { resetModelCatalogAsyncState, useModelCatalog } from "./modelCatalog";
import { useRemoteTarget } from "./remoteTarget";
import { resetScratchpadAsyncState } from "./scratchpad";
import { resetSessionAsyncState, useSessions } from "./sessions";
import {
  nextTargetGeneration,
  resetTargetGenerationForTests,
} from "./targetGeneration";
import {
  launchTaskSession,
  resetTaskLaunchInFlight,
} from "./taskLaunch";
import { useTasks } from "./tasks";
import { resetWorkflowGraphAsyncState, useWorkflowGraph } from "./workflowGraph";
import { useSessionTitleRecovery } from "../hooks/useSessionTitleRecovery";
import {
  resetWorkflowV2RuntimeForTests,
  runFollowUpPullNext,
} from "./workflowV2Runtime";

const SPACE = "/w/alpha";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeStage(
  slug: string,
  overrides: Partial<StageDto> = {},
): StageDto {
  return {
    spacePath: SPACE,
    slug,
    label: slug,
    sortOrder: 0,
    onEnter: "none",
    onEnterSkill: null,
    nextSlugs: null,
    auto: false,
    promptPrefix: null,
    positionX: null,
    positionY: null,
    ...overrides,
  };
}

function makeTask(overrides: Partial<TaskRow> = {}): TaskRow {
  return {
    id: "tsk_1",
    spacePath: SPACE,
    number: 1,
    title: "Audit isolation",
    body: null,
    specPath: null,
    stageSlug: "backlog",
    sortOrder: 0,
    createdAt: 1,
    updatedAt: 1,
    archived: false,
    tags: "",
    ...overrides,
  };
}

function makeSession(
  sessionId: string,
  overrides: Partial<SessionInfo> = {},
): SessionInfo {
  return {
    sessionId,
    cwd: SPACE,
    capabilities: {},
    archived: false,
    ...overrides,
  };
}

function seedOpenPull(): WorkflowLoopRunDto {
  const run: WorkflowLoopRunDto = {
    id: "run_local",
    spacePath: SPACE,
    actionId: "act_pull",
    startedAt: 1,
    finishedAt: null,
    tasksCompleted: 0,
    consecutiveFailures: 0,
    totalSteps: 1,
    totalCostUsd: null,
    stopReason: null,
  };
  vi.mocked(stepWorkflowLoop).mockResolvedValueOnce({
    pull: true,
    task: makeTask({ id: "tsk_pick" }),
    targetStage: makeStage("implement"),
    loopRun: run,
    stopReason: null,
  });
  useWorkflowGraph.setState({
    graphBySpace: {
      [SPACE]: { actions: [], edges: [], activeLoop: run },
    },
  });
  vi.mocked(getWorkflowGraph).mockResolvedValue({
    actions: [],
    edges: [],
    activeLoop: run,
  });
  return run;
}

function seedStartedPull(): void {
  seedOpenPull();
  useTasks.setState({
    boardsBySpace: {
      [SPACE]: [
        {
          stage: makeStage("backlog"),
          tasks: [
            {
              task: makeTask({ id: "tsk_pick" }),
              sessions: [],
              costUsd: null,
              artifactKeys: [],
              ready: false,
              readySessions: [],
            },
          ],
        },
        { stage: makeStage("implement"), tasks: [] },
      ],
    },
  });
  vi.mocked(startTaskSession).mockResolvedValue(makeSession("s_started"));
  vi.mocked(sendPrompt).mockResolvedValue("end_turn");
  vi.mocked(moveTask).mockResolvedValue({
    onEnter: "none",
    boostNote: null,
    boostError: null,
    archived: false,
  });
}

function pullNext(
  launch: Parameters<typeof runFollowUpPullNext>[0]["launchPulledTask"],
) {
  return runFollowUpPullNext({
    spacePath: SPACE,
    actionId: "act_pull",
    originSessionId: "ses_origin",
    originTaskId: "tsk_origin",
    launchPulledTask: launch,
  });
}

function makeHistoryPage(id: number, sessionId: string, text: string): HistoryPage {
  return {
    rows: [
      {
        id,
        sessionId,
        kind: "user",
        messageKey: null,
        payloadJson: JSON.stringify({ text }),
        createdAt: id * 1000,
      },
    ],
    hasMore: false,
    todos: null,
  };
}

const REMOTE_TARGET: RemoteTargetSummary = {
  deviceId: "dev-remote",
  name: "Remote Box",
  lanAddrs: ["10.0.0.5:43210"],
  will: "offline",
  expiresAt: "2999-01-01T00:00:00Z",
  isSelf: false,
};

const flushMicrotasks = () => new Promise<void>((r) => setTimeout(r, 0));

beforeEach(() => {
  resetStores();
  resetTargetGenerationForTests();
  useTasks.getState().reset();
  resetSessionAsyncState();
  resetModelCatalogAsyncState();
  resetWorkflowGraphAsyncState();
  resetChatAsyncState();
  resetScratchpadAsyncState();
  resetWorkflowV2RuntimeForTests();
  resetTaskLaunchInFlight();
  useModelCatalog.setState(useModelCatalog.getInitialState(), true);
  useWorkflowGraph.setState(useWorkflowGraph.getInitialState(), true);
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  vi.clearAllMocks();
  vi.mocked(listRemoteTaskSessions).mockResolvedValue([]);
  vi.mocked(chatListSessions).mockResolvedValue([]);
  vi.mocked(listSessions).mockResolvedValue([]);
  vi.mocked(listSpaces).mockResolvedValue([]);
  vi.mocked(sessionRecency).mockResolvedValue([]);
  vi.mocked(taskNumbers).mockResolvedValue([]);
  vi.mocked(listModels).mockResolvedValue([]);
  vi.mocked(listSkills).mockResolvedValue([]);
  vi.mocked(listAgentDefinitionsForSpace).mockResolvedValue([]);
  vi.mocked(releaseWorkflowLoopPick).mockResolvedValue(undefined);
  vi.mocked(remoteConnect).mockResolvedValue(undefined);
  vi.mocked(remoteDisconnect).mockResolvedValue(undefined);
  vi.mocked(remoteGetActiveTarget).mockResolvedValue({
    isRemote: false,
    target: null,
  });
  vi.mocked(remoteListTargets).mockResolvedValue({ targets: [REMOTE_TARGET] });
  vi.mocked(workflowAdvanceAdvice).mockResolvedValue({
    advance: false,
    stop: null,
    destination: null,
    reason: "unclaimed",
    maxSteps: 20,
    ceilingUsd: 10,
    taskId: "tsk_1",
    spacePath: SPACE,
    alreadyLaunched: false,
    startsNothing: false,
  });
  vi.mocked(workflowRunClose).mockResolvedValue(undefined);
  vi.mocked(getWorkflowGraph).mockResolvedValue({
    actions: [],
    edges: [],
    activeLoop: null,
  });
});

describe("remote-target async isolation — useTasks & taskPositionWrites", () => {
  it("drops stale load and refresh resolutions and rejections after a target switch", async () => {
    const loadDef = deferred<StageWithTasks[]>();
    vi.mocked(getBoard).mockReturnValueOnce(loadDef.promise);

    const loading = useTasks.getState().load(SPACE);
    nextTargetGeneration();
    useTasks.getState().reset();

    loadDef.resolve([{ stage: makeStage("backlog"), tasks: [] }]);
    await loading;
    expect(useTasks.getState().boardsBySpace).toEqual({});
    expect(useTasks.getState().error).toBeNull();

    const failDef = deferred<StageWithTasks[]>();
    vi.mocked(getBoard).mockReturnValueOnce(failDef.promise);
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const failingLoad = useTasks.getState().load(SPACE);
      nextTargetGeneration();
      useTasks.getState().reset();
      failDef.reject(new Error("old target failed"));
      await failingLoad;
      expect(useTasks.getState().error).toBeNull();
      expect(useTasks.getState().loading).toBe(false);

      const refreshDef = deferred<StageWithTasks[]>();
      vi.mocked(getBoard).mockReturnValueOnce(refreshDef.promise);
      const refreshing = useTasks.getState().refresh(SPACE);
      nextTargetGeneration();
      useTasks.getState().reset();
      refreshDef.resolve([{ stage: makeStage("doing"), tasks: [] }]);
      await refreshing;
      expect(useTasks.getState().boardsBySpace).toEqual({});
    } finally {
      consoleError.mockRestore();
    }
  });

  it("isolates setStagePosition in-flight map identity across reset()", async () => {
    const oldWrite = deferred<StageDto>();
    const newWrite = deferred<StageDto>();
    vi.mocked(setStagePosition)
      .mockReturnValueOnce(oldWrite.promise)
      .mockReturnValueOnce(newWrite.promise);

    useTasks.setState({
      boardsBySpace: {
        [SPACE]: [{ stage: makeStage("doing", { positionX: 10, positionY: 20 }), tasks: [] }],
      },
    });
    const oldPromise = useTasks.getState().setStagePosition(SPACE, "doing", 100, 200);

    nextTargetGeneration();
    useTasks.getState().reset();
    useTasks.setState({
      boardsBySpace: {
        [SPACE]: [{ stage: makeStage("doing", { positionX: 1, positionY: 2 }), tasks: [] }],
      },
    });
    const newPromise = useTasks.getState().setStagePosition(SPACE, "doing", 500, 600);

    // Resolving the OLD write after reset must NOT decrement the NEW target's
    // in-flight count, so a board load still keeps (500, 600).
    oldWrite.resolve(makeStage("doing", { positionX: 100, positionY: 200 }));
    await oldPromise;

    vi.mocked(getBoard).mockResolvedValueOnce([
      { stage: makeStage("doing", { positionX: 1, positionY: 2 }), tasks: [] },
    ]);
    await useTasks.getState().load(SPACE);
    expect(useTasks.getState().boardsBySpace[SPACE]?.[0]?.stage.positionX).toBe(500);
    expect(useTasks.getState().boardsBySpace[SPACE]?.[0]?.stage.positionY).toBe(600);

    newWrite.resolve(makeStage("doing", { positionX: 500, positionY: 600 }));
    await newPromise;
  });
});

describe("remote-target async isolation — useSessions & taskMove", () => {
  it("drops stale openSession and loadOlderHistory responses after a target switch", async () => {
    const initialDef = deferred<HistoryPage>();
    vi.mocked(loadHistory).mockReturnValueOnce(initialDef.promise);
    useSessions.setState({
      historySessions: [makeSession("s_old")],
    });

    useSessions.getState().openSession("s_old");
    nextTargetGeneration();
    resetSessionAsyncState();
    useSessions.setState(useSessions.getInitialState(), true);
    useSessions.setState({ activeSessionId: "s_old" });

    initialDef.resolve(makeHistoryPage(1, "s_old", "from old target"));
    await flushMicrotasks();
    expect(useSessions.getState().messages["s_old"]).toBeUndefined();

    const olderDef = deferred<HistoryPage>();
    vi.mocked(loadHistory).mockReturnValueOnce(olderDef.promise);
    useSessions.setState({
      messages: { s_page: [] },
      history: {
        s_page: {
          oldestRowId: 10,
          hasMore: true,
          loadingMore: false,
          generation: 1,
          epoch: 0,
        },
      },
    });
    const olderPromise = useSessions.getState().loadOlderHistory("s_page");
    nextTargetGeneration();
    useSessions.setState({
      messages: { s_page: [] },
      history: {
        s_page: {
          oldestRowId: 10,
          hasMore: true,
          loadingMore: true,
          generation: 1,
          epoch: 0,
        },
      },
    });
    olderDef.resolve(makeHistoryPage(5, "s_page", "stale older"));
    await olderPromise;
    expect(useSessions.getState().messages["s_page"]).toEqual([]);
    expect(useSessions.getState().history["s_page"]?.loadingMore).toBe(true);
  });

  it("drops stale refreshTaskNumbers and isolates startSessionInActiveSpace across switch", async () => {
    const badgeDef = deferred<Array<{ sessionId: string; taskNumber: number; stageSlug: string | null }>>();
    vi.mocked(taskNumbers).mockReturnValueOnce(badgeDef.promise);

    const badgePromise = useSessions.getState().refreshTaskNumbers();
    nextTargetGeneration();
    resetSessionAsyncState();
    useSessions.setState(useSessions.getInitialState(), true);
    badgeDef.resolve([{ sessionId: "s1", taskNumber: 7, stageSlug: "doing" }]);
    await badgePromise;
    expect(useSessions.getState().taskNumbers).toEqual({});

    const oldStart = deferred<SessionInfo>();
    const newStart = deferred<SessionInfo>();
    vi.mocked(startSession)
      .mockReturnValueOnce(oldStart.promise)
      .mockReturnValueOnce(newStart.promise);

    useSessions.setState({
      spaces: [{ path: SPACE, createdAt: 1, lastOpenedAt: 1, trusted: false }],
      activeSpacePath: SPACE,
    });
    const firstStart = useSessions.getState().startSessionInActiveSpace();

    nextTargetGeneration();
    resetSessionAsyncState();
    useSessions.setState(useSessions.getInitialState(), true);
    useSessions.setState({
      spaces: [{ path: SPACE, createdAt: 2, lastOpenedAt: 2, trusted: false }],
      activeSpacePath: SPACE,
    });
    // New target must NOT be blocked by the old target's in-flight start.
    const secondStart = useSessions.getState().startSessionInActiveSpace();
    expect(startSession).toHaveBeenCalledTimes(2);

    // Old start settling must not add its session or clear the new target's lock.
    oldStart.resolve(makeSession("s_stale"));
    await firstStart;
    expect(useSessions.getState().sessions).toEqual([]);

    // A duplicate call while the new target's start is still pending is suppressed.
    await useSessions.getState().startSessionInActiveSpace();
    expect(startSession).toHaveBeenCalledTimes(2);

    newStart.resolve(makeSession("s_fresh"));
    await secondStart;
    expect(useSessions.getState().sessions.map((s) => s.sessionId)).toEqual([
      "s_fresh",
    ]);
  });

  it("drops stale taskMove refreshArchivedRows results after a target switch", async () => {
    const moveOutcome: MoveTaskOutcome = {
      onEnter: "none",
      boostNote: null,
      boostError: null,
      archived: true,
    };
    const archivedListDef = deferred<SessionInfo[]>();
    vi.mocked(moveTask).mockResolvedValueOnce(moveOutcome);
    vi.mocked(listSessions).mockReturnValueOnce(archivedListDef.promise);

    const card = {
      task: makeTask({ id: "tsk_arch", stageSlug: "doing" }),
      sessions: [],
      costUsd: null,
      artifactKeys: [],
      ready: false,
      readySessions: [],
    };
    useTasks.setState({
      boardsBySpace: {
        [SPACE]: [
          { stage: makeStage("doing"), tasks: [card] },
          { stage: makeStage("archive"), tasks: [] },
        ],
      },
    });

    await useTasks.getState().moveTask(SPACE, "tsk_arch", "archive");
    nextTargetGeneration();
    useSessions.setState(useSessions.getInitialState(), true);

    archivedListDef.resolve([
      makeSession("s_archived", { archived: true }),
    ]);
    await flushMicrotasks();
    expect(useSessions.getState().archivedSessions).toEqual([]);
  });
});

describe("remote-target async isolation — modelCatalog, remoteTarget boot, taskLaunch", () => {
  it("isolates useModelCatalog.loadModels across target switches", async () => {
    const oldModels = deferred<ModelDto[]>();
    const newModels = deferred<ModelDto[]>();
    vi.mocked(listModels)
      .mockReturnValueOnce(oldModels.promise)
      .mockReturnValueOnce(newModels.promise);

    const first = useModelCatalog.getState().loadModels();
    nextTargetGeneration();
    resetModelCatalogAsyncState();
    useModelCatalog.setState(useModelCatalog.getInitialState(), true);

    const second = useModelCatalog.getState().loadModels();
    expect(listModels).toHaveBeenCalledTimes(2);

    oldModels.resolve([
      {
        id: "old-model",
        provider: "p1",
        contextWindow: 128000,
        supportsThinking: false,
        thinkingLevels: [],
        supportsTools: true,
        selectable: true,
      },
    ]);
    await first;
    expect(useModelCatalog.getState().models).toEqual([]);

    const freshModel: ModelDto = {
      id: "fresh-model",
      provider: "p2",
      contextWindow: 200000,
      supportsThinking: true,
      thinkingLevels: ["low"],
      supportsTools: true,
      selectable: true,
    };
    newModels.resolve([freshModel]);
    await second;
    expect(useModelCatalog.getState().models).toEqual([freshModel]);
  });

  it("does not run Local post-boot fetches when switchToLocal is superseded mid-boot", async () => {
    const bootSpaces = deferred<Array<{ path: string; createdAt: number; lastOpenedAt: number; trusted: boolean }>>();
    vi.mocked(listSpaces).mockReturnValueOnce(bootSpaces.promise);
    useRemoteTarget.setState({
      activeTarget: {
        kind: "remote",
        deviceId: REMOTE_TARGET.deviceId,
        name: REMOTE_TARGET.name,
      },
      targets: [REMOTE_TARGET],
    });

    const switchingLocal = useRemoteTarget.getState().switchToLocal();
    await flushMicrotasks();
    // Another target transition supersedes the Local boot before it settles.
    nextTargetGeneration();
    bootSpaces.resolve([]);
    await switchingLocal;

    expect(taskNumbers).not.toHaveBeenCalled();
    expect(listModels).not.toHaveBeenCalled();
  });

  it("swaps taskLaunch inFlight guard set on reset and suppresses pre-switch continuations", async () => {
    const oldMove = deferred<MoveTaskOutcome>();
    const newMove = deferred<MoveTaskOutcome>();
    vi.mocked(moveTask)
      .mockReturnValueOnce(oldMove.promise)
      .mockReturnValueOnce(newMove.promise);
    vi.mocked(startTaskSession).mockResolvedValue(makeSession("s_new"));
    vi.mocked(sendPrompt).mockResolvedValue("end_turn");

    const destination = {
      slug: "implement",
      label: "Implement",
      onEnterSkill: null,
      promptPrefix: null,
    };
    const catalogs = { skills: [], agents: [] };

    const staleLaunch = launchTaskSession(
      SPACE,
      makeTask({ id: "tsk_race", stageSlug: "backlog" }),
      destination,
      catalogs,
    );

    nextTargetGeneration();
    resetTaskLaunchInFlight();

    const freshLaunch = launchTaskSession(
      SPACE,
      makeTask({ id: "tsk_race", stageSlug: "backlog" }),
      destination,
      catalogs,
    );
    // The old launch settling after reset must neither launch a session nor
    // delete the new target's in-flight key.
    oldMove.resolve({
      onEnter: "none",
      boostNote: null,
      boostError: null,
      archived: false,
    });
    await expect(staleLaunch).resolves.toEqual({ sessionId: null, note: null });
    expect(startTaskSession).not.toHaveBeenCalled();

    // While the fresh launch is still holding `tsk_race`, a concurrent click is
    // still guarded (proving the stale launch's finally did not delete the key).
    await expect(
      launchTaskSession(
        SPACE,
        makeTask({ id: "tsk_race", stageSlug: "backlog" }),
        destination,
        catalogs,
      ),
    ).resolves.toEqual({ sessionId: null, note: null });

    newMove.resolve({
      onEnter: "none",
      boostNote: null,
      boostError: null,
      archived: false,
    });
    await expect(freshLaunch).resolves.toEqual({
      sessionId: "s_new",
      note: null,
    });
    expect(startTaskSession).toHaveBeenCalledTimes(1);
  });
});

describe("remote-target async isolation — useChat, useWorkflowGraph, useSessionTitleRecovery", () => {
  it("drops stale useChat.loadSessions and useWorkflowGraph.load responses after a target switch", async () => {
    const chatDef = deferred<ChatSessionRecord[]>();
    const graphDef = deferred<WorkflowGraphDto>();
    vi.mocked(chatListSessions).mockReturnValueOnce(chatDef.promise);
    vi.mocked(getWorkflowGraph).mockReturnValueOnce(graphDef.promise);

    const chatPromise = useChat.getState().loadSessions();
    const graphPromise = useWorkflowGraph.getState().load(SPACE);

    nextTargetGeneration();
    resetChatAsyncState();
    resetWorkflowGraphAsyncState();
    useChat.setState(useChat.getInitialState(), true);
    useWorkflowGraph.setState(useWorkflowGraph.getInitialState(), true);

    chatDef.resolve([
      { sessionId: "chat_old", createdAt: 1, title: "Old chat", archived: false },
    ]);
    graphDef.resolve({ actions: [], edges: [], activeLoop: null });
    await Promise.all([chatPromise, graphPromise]);

    expect(useChat.getState().sessions).toEqual([]);
    expect(useWorkflowGraph.getState().graphBySpace).toEqual({});
  });

  it("drops stale useSessionTitleRecovery results and allows a fresh focus read on the new target", async () => {
    const oldList = deferred<SessionInfo[]>();
    const newList = deferred<SessionInfo[]>();
    vi.mocked(listSessions)
      .mockReturnValueOnce(oldList.promise)
      .mockReturnValueOnce(newList.promise);

    useSessions.setState({
      sessions: [makeSession("s_shared", { title: "Local title" })],
    });
    const { unmount } = renderHook(() => useSessionTitleRecovery());
    try {
      window.dispatchEvent(new Event("focus"));
      expect(listSessions).toHaveBeenCalledTimes(1);

      nextTargetGeneration();
      useSessions.setState({
        sessions: [makeSession("s_shared", { title: "Remote initial" })],
      });

      // Focus on the new target starts a new recovery read immediately instead
      // of being wedged behind the old target's in-flight promise.
      window.dispatchEvent(new Event("focus"));
      expect(listSessions).toHaveBeenCalledTimes(2);

      // Resolving the OLD target's read must not overwrite the new target's title.
      oldList.resolve([makeSession("s_shared", { title: "Stale old title" })]);
      await act(async () => {
        await flushMicrotasks();
      });
      expect(useSessions.getState().sessions[0]?.title).toBe("Remote initial");

      // Resolving the NEW target's read updates the new target normally.
      newList.resolve([makeSession("s_shared", { title: "Fresh remote title" })]);
      await act(async () => {
        await flushMicrotasks();
      });
      expect(useSessions.getState().sessions[0]?.title).toBe(
        "Fresh remote title",
      );
    } finally {
      unmount();
    }
  });
});

describe("remote-target async isolation — queued session writes & applyWorkflowToSpace", () => {
  it("never invokes a queued setSpaceTrusted, reorderSessions, or reorderSpaces IPC after a target switch", async () => {
    const trustDef = deferred<void>();
    const reorderSessDef = deferred<void>();
    const reorderSpaceDef = deferred<void>();
    vi.mocked(setSpaceTrustedCommand).mockReturnValueOnce(trustDef.promise);
    vi.mocked(reorderSessionsCommand).mockReturnValueOnce(reorderSessDef.promise);
    vi.mocked(reorderSpacesCommand).mockReturnValueOnce(reorderSpaceDef.promise);

    useSessions.setState({
      spaces: [
        { path: "/w/alpha", trusted: false, createdAt: 1, lastOpenedAt: 1 },
        { path: "/w/beta", trusted: false, createdAt: 2, lastOpenedAt: 2 },
      ],
      sessions: [makeSession("s1"), makeSession("s2")],
    });

    // Queue two writes of each kind on Target A.
    useSessions.getState().setSpaceTrusted("/w/alpha", true);
    useSessions.getState().setSpaceTrusted("/w/alpha", false);

    const reorderSess1 = useSessions.getState().reorderSessions(["s2", "s1"]);
    const reorderSess2 = useSessions.getState().reorderSessions(["s1", "s2"]);

    const reorderSpace1 = useSessions.getState().reorderSpaces(["/w/beta", "/w/alpha"]);
    const reorderSpace2 = useSessions.getState().reorderSpaces(["/w/alpha", "/w/beta"]);

    // Let microtasks launch the first queued reorder IPCs.
    await flushMicrotasks();
    expect(setSpaceTrustedCommand).toHaveBeenCalledTimes(1);
    expect(reorderSessionsCommand).toHaveBeenCalledTimes(1);
    expect(reorderSpacesCommand).toHaveBeenCalledTimes(1);

    // Switch to Target B while the first writes are still in flight.
    nextTargetGeneration();
    resetSessionAsyncState();

    // Settle the first writes from Target A.
    trustDef.resolve(undefined);
    reorderSessDef.resolve(undefined);
    reorderSpaceDef.resolve(undefined);
    await Promise.all([reorderSess1, reorderSess2, reorderSpace1, reorderSpace2]);
    await flushMicrotasks();

    // The second queued writes must NEVER fire against Target B.
    expect(setSpaceTrustedCommand).toHaveBeenCalledTimes(1);
    expect(reorderSessionsCommand).toHaveBeenCalledTimes(1);
    expect(reorderSpacesCommand).toHaveBeenCalledTimes(1);
  });

  it("aborts applyWorkflowToSpace cleanly when the target switches during getBoard or an intermediate stage write", async () => {
    const doc: WorkflowDocument = {
      format: "archimedes.workflow",
      version: 2,
      name: "Test Workflow",
      settings: { strict: true, autoMaxSteps: 10, autoCeilingUsd: 5 },
      nodes: [
        {
          id: "plan",
          label: "Plan",
          skill: "specify",
          auto: true,
          promptPrefix: "Plan it",
          position: { x: 10, y: 20 },
          transitions: "explicit",
        },
      ],
      edges: [],
      actions: [],
    };

    // Case 1: target switches while getBoard is in flight.
    const boardDef = deferred<StageWithTasks[]>();
    vi.mocked(getBoard).mockReturnValueOnce(boardDef.promise);

    const applyingAfterBoard = applyWorkflowToSpace(SPACE, doc);
    nextTargetGeneration();
    boardDef.resolve([{ stage: makeStage("old-stage"), tasks: [] }]);
    await applyingAfterBoard;

    expect(createStage).not.toHaveBeenCalled();
    expect(renameStage).not.toHaveBeenCalled();
    expect(setStageSkill).not.toHaveBeenCalled();
    expect(setStageAuto).not.toHaveBeenCalled();
    expect(setStagePromptPrefix).not.toHaveBeenCalled();
    expect(setStagePosition).not.toHaveBeenCalled();
    expect(setStageNext).not.toHaveBeenCalled();
    expect(deleteStage).not.toHaveBeenCalled();
    expect(reorderStages).not.toHaveBeenCalled();
    expect(replaceWorkflowGraph).not.toHaveBeenCalled();
    expect(setBoardStrict).not.toHaveBeenCalled();
    expect(setAutoGuards).not.toHaveBeenCalled();

    // Case 2: target switches while createStage is in flight.
    vi.mocked(getBoard).mockResolvedValueOnce([
      { stage: makeStage("old-stage"), tasks: [] },
    ]);
    const createDef = deferred<StageDto>();
    vi.mocked(createStage).mockReturnValueOnce(createDef.promise);

    const applyingMidLoop = applyWorkflowToSpace(SPACE, doc);
    await flushMicrotasks();
    expect(createStage).toHaveBeenCalledTimes(1);

    nextTargetGeneration();
    createDef.resolve(makeStage("plan", { label: "plan" }));
    await applyingMidLoop;

    // No subsequent mutating IPCs may run after the target switch.
    expect(renameStage).not.toHaveBeenCalled();
    expect(setStageAuto).not.toHaveBeenCalled();
    expect(setStagePromptPrefix).not.toHaveBeenCalled();
    expect(setStagePosition).not.toHaveBeenCalled();
    expect(setStageNext).not.toHaveBeenCalled();
    expect(deleteStage).not.toHaveBeenCalled();
    expect(reorderStages).not.toHaveBeenCalled();
    expect(replaceWorkflowGraph).not.toHaveBeenCalled();
    expect(setBoardStrict).not.toHaveBeenCalled();
    expect(setAutoGuards).not.toHaveBeenCalled();
  });
});

describe("remote-target async isolation — failed switches and owned cleanup", () => {
  it("keeps a pending Local chat start alive when a remote connect fails", async () => {
    const start = deferred<SessionInfo>();
    vi.mocked(chatStartSession).mockReturnValueOnce(start.promise);
    vi.mocked(remoteConnect).mockRejectedValueOnce(new Error("connect failed"));

    const starting = useChat.getState().startSession();
    expect(useChat.getState().loading).toBe(true);

    await useRemoteTarget.getState().switchToRemote(REMOTE_TARGET);
    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(useChat.getState().loading).toBe(true);

    start.resolve(makeSession("chat_local"));
    await expect(starting).resolves.toBe("chat_local");
    expect(useChat.getState().loading).toBe(false);
    expect(useChat.getState().activeSessionId).toBe("chat_local");
  });

  it("defers a saved pick release until its owning target is active again", async () => {
    const step = deferred<{
      pull: true;
      task: TaskRow;
      targetStage: StageDto;
      loopRun: WorkflowLoopRunDto;
      stopReason: null;
    }>();
    vi.mocked(stepWorkflowLoop).mockReturnValueOnce(step.promise);
    const launch = vi.fn();

    const pulling = pullNext(launch);

    await useRemoteTarget.getState().switchToRemote(REMOTE_TARGET);
    const run: WorkflowLoopRunDto = {
      id: "run_local",
      spacePath: SPACE,
      actionId: "act_pull",
      startedAt: 1,
      finishedAt: null,
      tasksCompleted: 0,
      consecutiveFailures: 0,
      totalSteps: 1,
      totalCostUsd: null,
      stopReason: null,
    };
    step.resolve({
      pull: true,
      task: makeTask({ id: "tsk_pick" }),
      targetStage: makeStage("implement"),
      loopRun: run,
      stopReason: null,
    });
    await pulling;

    expect(launch).not.toHaveBeenCalled();
    expect(releaseWorkflowLoopPick).not.toHaveBeenCalled();

    await useRemoteTarget.getState().switchToLocal();
    await vi.waitFor(() =>
      expect(releaseWorkflowLoopPick).toHaveBeenCalledWith("run_local", "tsk_pick"),
    );
  });

  it("keeps a started pulled Task's pick when a failed connect interrupts badge refresh", async () => {
    seedStartedPull();
    const badge = deferred<never[]>();
    vi.mocked(taskNumbers).mockReturnValueOnce(badge.promise);
    vi.mocked(remoteConnect).mockRejectedValueOnce(new Error("connect failed"));

    const pulling = pullNext((spacePath, task, destination, catalogs) =>
      launchTaskSession(spacePath, task, destination, catalogs, {
        select: false,
        sessionMode: "new",
      }),
    );
    await vi.waitFor(() => expect(sendPrompt).toHaveBeenCalledTimes(1));
    await useRemoteTarget.getState().switchToRemote(REMOTE_TARGET);
    badge.resolve([]);
    await pulling;

    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(startTaskSession).toHaveBeenCalledWith(SPACE, "tsk_pick", null);
    expect(sendPrompt).toHaveBeenCalledTimes(1);
    expect(releaseWorkflowLoopPick).not.toHaveBeenCalled();
  });

  it("keeps the dispatched outcome when a generation change collapses badge refresh", async () => {
    seedStartedPull();
    const badge = deferred<never[]>();
    vi.mocked(taskNumbers).mockReturnValueOnce(badge.promise);

    const pulling = pullNext((spacePath, task, destination, catalogs) =>
      launchTaskSession(spacePath, task, destination, catalogs, {
        select: false,
        sessionMode: "new",
      }),
    );
    await vi.waitFor(() => expect(sendPrompt).toHaveBeenCalledTimes(1));
    await useRemoteTarget.getState().switchToRemote(REMOTE_TARGET);
    badge.resolve([]);
    await pulling;

    expect(startTaskSession).toHaveBeenCalledWith(SPACE, "tsk_pick", null);
    expect(sendPrompt).toHaveBeenCalledTimes(1);
    expect(releaseWorkflowLoopPick).not.toHaveBeenCalled();
  });

  it("keeps a remote dispatch pick when its outcome has no local session id", async () => {
    seedOpenPull();
    const launch = vi.fn().mockResolvedValue({
      sessionId: null,
      note: null,
      remoteSession: {
        taskId: "tsk_pick",
        deviceId: REMOTE_TARGET.deviceId,
        deviceName: REMOTE_TARGET.name,
        sessionId: "arch_remote",
        stageSlug: "implement",
        status: "running",
        updatedAt: 1,
      },
    });
    const pulling = pullNext(launch);
    await vi.waitFor(() => expect(launch).toHaveBeenCalledTimes(1));
    await pulling;

    expect(releaseWorkflowLoopPick).not.toHaveBeenCalled();
  });

  it("releases a picked Task when the launch rejects in the current target", async () => {
    seedOpenPull();
    const launch = vi.fn().mockRejectedValue(new Error("start failed"));

    await pullNext(launch);

    expect(releaseWorkflowLoopPick).toHaveBeenCalledWith("run_local", "tsk_pick");
  });

  it("releases a picked Task when a stale launch genuinely started nothing", async () => {
    seedOpenPull();
    const outcome = deferred<{ sessionId: null; note: null }>();
    const launch = vi.fn().mockReturnValue(outcome.promise);
    const pulling = pullNext(launch);
    await vi.waitFor(() => expect(launch).toHaveBeenCalledTimes(1));
    await useRemoteTarget.getState().switchToRemote(REMOTE_TARGET);
    outcome.resolve({ sessionId: null, note: null });
    await pulling;

    expect(launch).toHaveBeenCalledTimes(1);
    await useRemoteTarget.getState().switchToLocal();
    await vi.waitFor(() =>
      expect(releaseWorkflowLoopPick).toHaveBeenCalledWith("run_local", "tsk_pick"),
    );
  });

  it("releases a saved pick when a target switch interrupts catalog reads", async () => {
    vi.mocked(stepWorkflowLoop).mockResolvedValueOnce({
      pull: true,
      task: makeTask({ id: "tsk_pick" }),
      targetStage: makeStage("implement"),
      loopRun: {
        id: "run_local",
        spacePath: SPACE,
        actionId: "act_pull",
        startedAt: 1,
        finishedAt: null,
        tasksCompleted: 0,
        consecutiveFailures: 0,
        totalSteps: 1,
        totalCostUsd: null,
        stopReason: null,
      },
      stopReason: null,
    });
    useWorkflowGraph.setState({
      graphBySpace: {
        [SPACE]: {
          actions: [],
          edges: [],
          activeLoop: {
            id: "run_local",
            spacePath: SPACE,
            actionId: "act_pull",
            startedAt: 1,
            finishedAt: null,
            tasksCompleted: 0,
            consecutiveFailures: 0,
            totalSteps: 1,
            totalCostUsd: null,
            stopReason: null,
          },
        },
      },
    });
    const catalog = deferred<never[]>();
    vi.mocked(listSkills).mockReturnValueOnce(catalog.promise);
    const launch = vi.fn();

    const pulling = pullNext(launch);
    await flushMicrotasks();
    await useRemoteTarget.getState().switchToRemote(REMOTE_TARGET);
    catalog.resolve([]);
    await pulling;

    expect(launch).not.toHaveBeenCalled();
    expect(releaseWorkflowLoopPick).not.toHaveBeenCalled();

    await useRemoteTarget.getState().switchToLocal();
    await vi.waitFor(() =>
      expect(releaseWorkflowLoopPick).toHaveBeenCalledWith("run_local", "tsk_pick"),
    );
  });
});
