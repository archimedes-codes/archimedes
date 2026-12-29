import {
  listAgentDefinitionsForSpace,
  listSkills,
  recordWorkflowLoopFailure,
  releaseWorkflowLoopPick,
  stepWorkflowLoop,
  type StageDto,
  type TaskRow,
} from "../lib/tauri";
import type { TaskLaunchDestination } from "../lib/taskPrompt";
import type { TaskLaunchOutcome } from "./taskLaunch";
import { describeIpcError } from "../lib/ipcError";
import { ARCHIVE_STAGE_SLUG } from "../lib/archiveStage";
import { LOOP_STOP_REASON_STOPPED } from "../lib/loopStopReason";
import { liveSessionsInSpace, useSessions } from "./sessions";
import { useWorkflowGraph } from "./workflowGraph";
import {
  currentTargetGeneration,
  currentTargetIdentity,
  currentTargetOperation,
  isCurrentTargetGeneration,
  isCurrentTargetOperation,
  subscribeTargetIdentity,
} from "./targetGeneration";

interface PendingPickRelease {
  identity: string;
  runId: string;
  taskId: string;
}

const pendingPickReleases = new Map<string, PendingPickRelease>();

function releasePickOnOwningTarget(
  identity: string,
  runId: string,
  taskId: string,
): void {
  const key = `${identity}\0${runId}\0${taskId}`;
  if (identity === currentTargetIdentity()) {
    void releaseWorkflowLoopPick(runId, taskId).catch(() => {});
    return;
  }
  pendingPickReleases.set(key, { identity, runId, taskId });
}

/** Release reservations only while the target that owns them is active. */
function flushPendingPickReleases(identity: string): void {
  for (const [key, pending] of pendingPickReleases) {
    if (pending.identity !== identity) continue;
    pendingPickReleases.delete(key);
    void releaseWorkflowLoopPick(pending.runId, pending.taskId).catch(() => {});
  }
}

subscribeTargetIdentity(flushPendingPickReleases);

/** Test-only reset for the module-level cleanup registry. */
export function resetWorkflowV2RuntimeForTests(): void {
  pendingPickReleases.clear();
}

export type PulledTaskLauncher = (
  spacePath: string,
  task: TaskRow,
  destination: TaskLaunchDestination,
  catalogs: {
    skills: Awaited<ReturnType<typeof listSkills>>;
    agents: Awaited<ReturnType<typeof listAgentDefinitionsForSpace>>;
  },
) => Promise<TaskLaunchOutcome>;

export function handoffInstructionsFor(fromStage: string, toStage: string): string {
  return (
    `Summarize the work completed in stage "${fromStage}" so we can cleanly ` +
    `continue this Task in stage "${toStage}". Preserve key decisions, file paths, ` +
    `open questions, and verification results.`
  );
}

function stopSentenceFor(reason: string): string {
  switch (reason) {
    case "queue_empty":
      return "Ralph loop finished: no more eligible Tasks in the source column.";
    case "max_tasks":
      return "Ralph loop stopped: reached the max tasks limit for this loop.";
    case "cost_ceiling":
      return "Ralph loop stopped: reached the cumulative USD spend ceiling.";
    case "consecutive_failures":
      return "Ralph loop paused: tripped the consecutive-failures circuit breaker.";
    case "no_target_stage":
      return "Ralph loop stopped: could not resolve a target Stage for the pulled Task.";
    case "action_missing":
      return "Ralph loop stopped: the Pull next action no longer exists.";
    // THE STOP THAT STICKS. `step_workflow_loop` refuses to pull while the Space's last
    // run was stopped by a person, and this is the sentence that says so — which is what
    // tells the difference between "the loop was told to stop" and a bound tripping.
    case LOOP_STOP_REASON_STOPPED:
      return "Ralph loop stopped: you stopped this loop.";
    default:
      return `Ralph loop stopped (${reason}).`;
  }
}

/**
 * Record one failed turn against the Space's open loop run, honouring the action's OWN
 * configured failure limit.
 *
 * WHY THE LIMIT HAS TO BE READ HERE: `record_workflow_loop_failure` takes the limit as an
 * argument and falls back to `DEFAULT_LOOP_MAX_FAILURES` (two) when it is `None`, and the
 * bound lives in the pull_next action's `config_json` — reachable from the graph slice
 * already in hand via `WorkflowGraphRow.actions[].configJson`. Passing nothing therefore
 * made a configured limit of `1` stop on the SECOND failure and a configured limit above
 * two stop on the second, i.e. the user's setting was silently ignored in BOTH directions.
 *
 * An unparseable config answers `null`, which is the SAME reading "not configured" gives:
 * a malformed `config_json` degrades to the shipped default rather than to "unbounded".
 */
function configuredFailureLimit(
  spacePath: string,
  activeLoop: { id: string; actionId: string } | null | undefined,
): number | null {
  if (!activeLoop) return null;
  const action = useWorkflowGraph
    .getState()
    .graphBySpace[spacePath]
    ?.actions.find((a) => a.id === activeLoop.actionId);
  if (!action) return null;
  try {
    const parsed: unknown = JSON.parse(action.configJson);
    if (typeof parsed !== "object" || parsed === null) return null;
    const limit = (parsed as { maxConsecutiveFailures?: unknown })
      .maxConsecutiveFailures;
    return typeof limit === "number" && Number.isFinite(limit) && limit > 0
      ? Math.floor(limit)
      : null;
  } catch {
    return null;
  }
}

/**
 * Record one failed turn against the loop that owns it.
 *
 * THE COLD CACHE IS NOT A REASON TO SKIP, and that is the fix rather than a fallback.
 * This used to return early when `graphBySpace[spacePath]?.activeLoop` was absent, which
 * is exactly the state while the canvas's fire-and-forget `load` is in flight — or after
 * one that failed. A pulled Task that failed in that window was never recorded, so a
 * loop could burn its whole failure allowance with the counter never moving and its
 * consecutive-failures bound never tripping.
 *
 * The DATABASE is the authority: the report is submitted unconditionally with the
 * action and task identity attached, and `record_workflow_loop_failure` declines in SQL a
 * run that is not this action's or whose loop did not select this task. That second half
 * is what stops an UNRELATED cancelled card in the same Space from charging — and
 * stopping — a loop that never saw it, which was the other half of the same call.
 *
 * `activeLoop` is still read, for ONE reason only: the configured failure limit lives in
 * the pull_next action's `config_json`, and without it the bound falls back to the shipped
 * default. A cold cache therefore costs the CONFIGURED limit and nothing else, where
 * before it cost the whole report.
 */
export async function reportLoopFailureIfActive(params: {
  spacePath: string;
  /** The action whose loop this failure belongs to, when the caller knows it. */
  actionId?: string | null;
  /** The card whose turn failed — the identity the pick table is matched on. */
  originTaskId?: string | null;
}): Promise<void> {
  const { spacePath, actionId = null, originTaskId = null } = params;
  const generation = currentTargetGeneration();
  try {
    const active = useWorkflowGraph.getState().graphBySpace[spacePath]?.activeLoop;
    await recordWorkflowLoopFailure(
      spacePath,
      configuredFailureLimit(spacePath, active),
      actionId ?? active?.actionId ?? null,
      originTaskId,
    );
    if (isCurrentTargetGeneration(generation)) {
      void useWorkflowGraph.getState().load(spacePath);
    }
  } catch {
    // Best-effort: never disrupt turn settle reporting.
  }
}

export async function runFollowUpPullNext(params: {
  spacePath: string;
  actionId: string;
  originSessionId: string;
  /** The card whose turn is settling — the one whose accumulated spend the loop's
   *  ceiling is judged against. `null` when the caller has no card. */
  originTaskId?: string | null;
  costDeltaUsd?: number | null;
  launchPulledTask: PulledTaskLauncher;
}): Promise<void> {
  const {
    spacePath,
    actionId,
    originSessionId,
    originTaskId,
    costDeltaUsd,
    launchPulledTask,
  } = params;
  const generation = currentTargetGeneration();
  const operation = currentTargetOperation();
  const identity = currentTargetIdentity();
  let runId: string | null = null;
  let pickedTaskId: string | null = null;
  try {
    // EVERY LIVE SESSION IN THE SPACE, and not only the ones with a turn in progress.
    // The queue policy already excludes a Task that has ANY live Session, and this list is
    // what the database filters on — so building it from `inTurn` alone left an idle live
    // Session's Task eligible and let the loop start work on a card already open in
    // another Session. `liveSessionsInSpace` is the live-id list the rest of the app uses
    // for exactly this question, so it is called rather than re-spelled. A Session that
    // is STORED but not live stays eligible, which is the other half of the policy.
    const sessionsState = useSessions.getState();
    const runningSessionIds = liveSessionsInSpace(
      sessionsState.sessions,
      spacePath,
    );

    const verdict = await stepWorkflowLoop({
      spacePath,
      actionId,
      originTaskId: originTaskId ?? null,
      costDeltaUsd: costDeltaUsd ?? null,
      runningSessionIds,
    });
    runId = verdict.loopRun?.id ?? null;
    pickedTaskId = verdict.task?.id ?? null;
    if (
      !isCurrentTargetGeneration(generation) ||
      !isCurrentTargetOperation(operation)
    ) {
      if (verdict.pull && runId && pickedTaskId) {
        releasePickOnOwningTarget(identity, runId, pickedTaskId);
      }
      return;
    }

    void useWorkflowGraph.getState().load(spacePath);
    // THE RUN IS RE-CHECKED BEFORE THE LAUNCH, and the window is the two catalog reads
    // below. A verdict that returns `pull: true` is a DECISION, and what happens between
    // the decision and the move is a Stop the user can press: the helper used to await
    // `listSkills` + `listAgentDefinitionsForSpace` and then launch with no re-read, so a
    // loop stopped inside that window still started work — and a stopped run cannot be
    // un-stopped from the frontend, so the work arrived after the person had ended it.
    //
    // The check is the graph slice the refresh above just wrote, and it is deliberately
    // cheap: one selector read, no IPC. A run that is no longer open, or is no longer THIS
    // action's, releases the Task's reservation and stops.
    const stillOpen =
      useWorkflowGraph.getState().graphBySpace[spacePath]?.activeLoop ?? null;
    if (
      !stillOpen ||
      (runId !== null && stillOpen.id !== runId) ||
      stillOpen.actionId !== actionId
    ) {
      if (runId !== null && pickedTaskId) {
        releasePickOnOwningTarget(identity, runId, pickedTaskId);
      }
      return;
    }

    if (!verdict.pull || !verdict.task || !verdict.targetStage) {
      if (verdict.stopReason) {
        useSessions
          .getState()
          .addSystemLine(originSessionId, stopSentenceFor(verdict.stopReason));
      }
      return;
    }

    const [skills, agents] = await Promise.all([
      listSkills(spacePath),
      listAgentDefinitionsForSpace(spacePath),
    ]);
    if (
      !isCurrentTargetGeneration(generation) ||
      !isCurrentTargetOperation(operation)
    ) {
      if (runId && pickedTaskId) {
        releasePickOnOwningTarget(identity, runId, pickedTaskId);
      }
      return;
    }
    const target: StageDto = verdict.targetStage;
    const destination: TaskLaunchDestination = {
      slug: target.slug,
      label: target.label,
      onEnterSkill: target.onEnterSkill,
      promptPrefix: target.promptPrefix,
      launches: target.slug !== ARCHIVE_STAGE_SLUG,
    };

    useSessions
      .getState()
      .addSystemLine(
        originSessionId,
        `Ralph loop pulling T${verdict.task.number} (“${verdict.task.title}”) into ${target.label}.`,
      );

    const outcome = await launchPulledTask(spacePath, verdict.task, destination, {
      skills,
      agents,
    });
    const started =
      outcome.sessionId !== null ||
      outcome.remoteSession !== undefined ||
      outcome.startedNothing === true;
    if (
      !isCurrentTargetGeneration(generation) ||
      !isCurrentTargetOperation(operation)
    ) {
      // A dispatch can finish before a stale token is observed. Only a genuine
      // no-start outcome releases the reservation; dispatched work owns its pick.
      if (!started && runId && pickedTaskId) {
        releasePickOnOwningTarget(identity, runId, pickedTaskId);
      }
      return;
    }
    // `launchTaskSession` RESOLVES with `{ sessionId: null }` when another launch holds
    // the card's guard, and this helper used to `await` the call and throw the answer
    // away — typed `Promise<unknown>`, so nothing on this side could even see the
    // difference. An un-released pick makes the Task ineligible for every LATER loop in
    // the Space, so a guard trip here would cost the Task for the life of the app.
    //
    // `startedNothing` is deliberately NOT released-and-reported: it is the intentional
    // Archive / `SAVE_ONLY` outcome, the work is over rather than abandoned, and the
    // credit path spends the pick instead.
    if (!started && runId) {
      releasePickOnOwningTarget(identity, runId, verdict.task.id);
      useSessions
        .getState()
        .addSystemLine(
          originSessionId,
          `Ralph loop could not start T${verdict.task.number} — another launch holds that card.`,
        );
    }
  } catch (err) {
    if (
      !isCurrentTargetGeneration(generation) ||
      !isCurrentTargetOperation(operation)
    ) {
      if (runId && pickedTaskId) {
        releasePickOnOwningTarget(identity, runId, pickedTaskId);
      }
      return;
    }
    if (runId && pickedTaskId) {
      releasePickOnOwningTarget(identity, runId, pickedTaskId);
    }
    const msg = describeIpcError(err);
    useSessions
      .getState()
      .addSystemLine(originSessionId, `Ralph loop could not pull next Task: ${msg}`);
  }
}
