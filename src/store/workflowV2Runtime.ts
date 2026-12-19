import {
  listAgentDefinitionsForSpace,
  listSkills,
  recordWorkflowLoopFailure,
  stepWorkflowLoop,
  type StageDto,
  type TaskRow,
  type WorkflowGraphDto,
} from "../lib/tauri";
import type { TaskLaunchDestination } from "../lib/taskPrompt";
import { ARCHIVE_STAGE_SLUG } from "../lib/archiveStage";
import { LOOP_STOP_REASON_STOPPED } from "../lib/loopStopReason";
import { useSessions } from "./sessions";
import { useWorkflowGraph } from "./workflowGraph";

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
  activeLoop: WorkflowGraphDto["activeLoop"],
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

export async function reportLoopFailureIfActive(spacePath: string): Promise<void> {
  try {
    const active = useWorkflowGraph.getState().graphBySpace[spacePath]?.activeLoop;
    if (!active) return;
    await recordWorkflowLoopFailure(
      spacePath,
      configuredFailureLimit(spacePath, active),
    );
    void useWorkflowGraph.getState().load(spacePath);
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
  launchPulledTask: (
    spacePath: string,
    task: TaskRow,
    destination: TaskLaunchDestination,
    catalogs: {
      skills: Awaited<ReturnType<typeof listSkills>>;
      agents: Awaited<ReturnType<typeof listAgentDefinitionsForSpace>>;
    },
  ) => Promise<unknown>;
}): Promise<void> {
  const {
    spacePath,
    actionId,
    originSessionId,
    originTaskId,
    costDeltaUsd,
    launchPulledTask,
  } = params;
  try {
    const runningSessionIds = Object.entries(useSessions.getState().inTurn)
      .filter(([, active]) => active)
      .map(([id]) => id);

    const verdict = await stepWorkflowLoop({
      spacePath,
      actionId,
      originTaskId: originTaskId ?? null,
      costDeltaUsd: costDeltaUsd ?? null,
      runningSessionIds,
    });

    void useWorkflowGraph.getState().load(spacePath);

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

    await launchPulledTask(spacePath, verdict.task, destination, {
      skills,
      agents,
    });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    useSessions
      .getState()
      .addSystemLine(originSessionId, `Ralph loop could not pull next Task: ${msg}`);
  }
}
