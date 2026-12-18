import {
  listAgentDefinitionsForSpace,
  listSkills,
  recordWorkflowLoopFailure,
  stepWorkflowLoop,
  type StageDto,
  type TaskRow,
} from "../lib/tauri";
import type { TaskLaunchDestination } from "../lib/taskPrompt";
import { ARCHIVE_STAGE_SLUG } from "../lib/archiveStage";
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
    default:
      return `Ralph loop stopped (${reason}).`;
  }
}

export async function reportLoopFailureIfActive(spacePath: string): Promise<void> {
  try {
    const active = useWorkflowGraph.getState().graphBySpace[spacePath]?.activeLoop;
    if (!active) return;
    await recordWorkflowLoopFailure(spacePath);
    void useWorkflowGraph.getState().load(spacePath);
  } catch {
    // Best-effort: never disrupt turn settle reporting.
  }
}

export async function runFollowUpPullNext(params: {
  spacePath: string;
  actionId: string;
  originSessionId: string;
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
  const { spacePath, actionId, originSessionId, costDeltaUsd, launchPulledTask } =
    params;
  try {
    const runningSessionIds = Object.entries(useSessions.getState().inTurn)
      .filter(([, active]) => active)
      .map(([id]) => id);

    const verdict = await stepWorkflowLoop({
      spacePath,
      actionId,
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
