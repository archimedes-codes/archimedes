import { useState, type ReactNode } from "react";
import {
  ArchiveIcon,
  ArrowRightIcon,
  ExternalLinkIcon,
  MonitorIcon,
  PlayIcon,
  SendIcon,
} from "lucide-react";
import {
  remoteListTargets,
  type RemoteTargetSummary,
  type TaskRow,
} from "../../lib/tauri";
import { ARCHIVE_STAGE_SLUG } from "../../lib/archiveStage";
import { useRemoteTarget } from "../../store/remoteTarget";
import { useRemoteTasks } from "../../store/remoteTasks";
import { useTasks } from "../../store/tasks";
import type { TaskCardProps } from "../TaskCard";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "../ui/context-menu";

export interface TaskCardContextMenuProps {
  task: TaskRow;
  spacePath: string;
  launchStep?: TaskCardProps["launchStep"];
  onOpenTask: () => void;
  children: ReactNode;
}

/**
 * Right-click context menu for a Task Board card (Local mode only).
 */
export function TaskCardContextMenu({
  task,
  spacePath,
  launchStep,
  onOpenTask,
  children,
}: TaskCardContextMenuProps) {
  const isLocal = useRemoteTarget((s) => s.activeTarget.kind === "local");
  const targets = useRemoteTarget((s) => s.targets);
  const columns = useTasks((s) => s.boardsBySpace[spacePath]);
  const moveTask = useTasks((s) => s.moveTask);
  const [dispatching, setDispatching] = useState(false);

  if (!isLocal) {
    return <>{children}</>;
  }

  const allStages = (columns ?? []).map((c) => c.stage);
  const moveStages = allStages.filter((stage) => stage.slug !== task.stageSlug);
  const hasArchiveStage =
    task.stageSlug !== ARCHIVE_STAGE_SLUG &&
    allStages.some((stage) => stage.slug === ARCHIVE_STAGE_SLUG);

  const handleOpenChange = (open: boolean) => {
    if (!open) return;
    void remoteListTargets()
      .then((res) => {
        if (useRemoteTarget.getState().activeTarget.kind === "local") {
          useRemoteTarget.getState().setTargets(res.targets);
        }
      })
      .catch(() => {});
  };

  const handleDispatch = (target: RemoteTargetSummary) => {
    if (dispatching) return;
    setDispatching(true);
    const bodyText = (task.body ?? "").trim();
    const prompt =
      bodyText.length > 0 ? `${task.title}\n\n${bodyText}` : task.title;
    void useRemoteTasks
      .getState()
      .dispatch(spacePath, task.id, target, task.stageSlug, prompt)
      .catch((err) => {
        console.error(
          `Failed to dispatch task ${task.id} to ${target.name}:`,
          err,
        );
      })
      .finally(() => {
        setDispatching(false);
      });
  };

  return (
    <ContextMenu onOpenChange={handleOpenChange}>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem onSelect={onOpenTask}>
          <ExternalLinkIcon className="size-4" />
          <span>Open task</span>
        </ContextMenuItem>
        {moveStages.length > 0 && (
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <ArrowRightIcon className="size-4" />
              <span>Move to stage</span>
            </ContextMenuSubTrigger>
            <ContextMenuSubContent>
              {moveStages.map((stage) => (
                <ContextMenuItem
                  key={stage.slug}
                  onSelect={() => {
                    void moveTask(spacePath, task.id, stage.slug).catch((err) => {
                      console.error("Failed to move task:", err);
                    });
                  }}
                >
                  <span className="truncate">{stage.label}</span>
                </ContextMenuItem>
              ))}
            </ContextMenuSubContent>
          </ContextMenuSub>
        )}
        {launchStep !== undefined && launchStep.launchReady && (
          <ContextMenuItem
            onSelect={() => launchStep.onLaunch(launchStep.destination)}
          >
            <PlayIcon className="size-4" />
            <span>Start session</span>
          </ContextMenuItem>
        )}
        {targets.length > 0 && (
          <ContextMenuSub>
            <ContextMenuSubTrigger>
              <SendIcon className="size-4" />
              <span>Dispatch to remote</span>
            </ContextMenuSubTrigger>
            <ContextMenuSubContent>
              {targets.map((target) => (
                <ContextMenuItem
                  key={target.deviceId}
                  disabled={dispatching}
                  onSelect={() => handleDispatch(target)}
                >
                  <MonitorIcon className="size-4 text-foreground-subtle" />
                  <span className="truncate">{target.name}</span>
                </ContextMenuItem>
              ))}
            </ContextMenuSubContent>
          </ContextMenuSub>
        )}
        {hasArchiveStage && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem
              onSelect={() => {
                void moveTask(spacePath, task.id, ARCHIVE_STAGE_SLUG).catch(
                  (err) => {
                    console.error("Failed to archive task:", err);
                  },
                );
              }}
            >
              <ArchiveIcon className="size-4" />
              <span>Archive task</span>
            </ContextMenuItem>
          </>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}
