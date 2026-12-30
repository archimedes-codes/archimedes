import {
  ArchiveIcon,
  ArchiveXIcon,
  SquareIcon,
  Trash2Icon,
} from "lucide-react";
import type { DragReorderHandlers, DropEdge } from "../hooks/useDragReorder";
import type { SessionStatus } from "../hooks/useSessionStatus";
import type { TaskBadge } from "../lib/tauri";
import { cn } from "./lib/utils";
import type { RowButtonProps } from "./RowButton";
import { SessionListRow } from "./SessionListRow";
import { SidebarTrafficLight } from "./SidebarTrafficLight";
import {
  ROW_HOVER_ACTION,
  SESSION_ROW_ACTION_ROW,
} from "./spaces/sessionRowStyles";
import { Button } from "./ui/button";

export type SidebarSessionRowProps = Omit<
  RowButtonProps,
  "onClick" | "className" | "title" | "children"
> & {
  title: string;
  active: boolean;
  time: string | null;
  status: SessionStatus;
  isLive: boolean;
  inTurn: boolean;
  badge?: TaskBadge | null;
  drag?: DragReorderHandlers;
  dropEdge?: DropEdge | null;
  onOpen: () => void;
  onStop?: () => void;
  onArchive?: () => void;
};

/**
 * Reusable sidebar row for any active or stored session (shared by Spaces and
 * Chat).
 *
 * Follows the Spaces visual contract: no leading dot so titles align to the
 * rail, the traffic-light dot (`running` green / `waiting` blue) sits in the
 * RIGHT slot in place of the timestamp, and idle rows keep their relative
 * recency stamp beside one muted dot in a single trailing cluster. Hover
 * reveals Stop (when live) + Archive.
 */
export function SidebarSessionRow({
  title,
  active,
  time,
  status,
  isLive,
  inTurn,
  badge = null,
  drag,
  dropEdge = null,
  onOpen,
  onStop,
  onArchive,
  ...rest
}: SidebarSessionRowProps) {
  const actions =
    (isLive && onStop) || onArchive ? (
      <>
        {isLive && onStop && (
          <Button
            type="button"
            draggable={false}
            variant="ghost"
            size="icon-sm"
            title={inTurn ? "Stop this turn" : "Stop this session"}
            aria-label={`Stop ${title}`}
            onClick={(e) => {
              e.stopPropagation();
              onStop();
            }}
            className={cn(ROW_HOVER_ACTION, SESSION_ROW_ACTION_ROW)}
          >
            <SquareIcon className="size-4" />
          </Button>
        )}
        {onArchive && (
          <Button
            type="button"
            draggable={false}
            variant="ghost"
            size="icon-sm"
            title="Archive"
            aria-label={`Archive ${title}`}
            onClick={(e) => {
              e.stopPropagation();
              onArchive();
            }}
            className={cn(ROW_HOVER_ACTION, SESSION_ROW_ACTION_ROW)}
          >
            <ArchiveIcon className="size-4" />
          </Button>
        )}
      </>
    ) : undefined;

  const idle = status === "live" || status === "stored";
  const state =
    status === "running" || status === "waiting" ? (
      <SidebarTrafficLight
        indicator={status === "running" ? "working" : "attention"}
      />
    ) : idle ? (
      <span className="flex shrink-0 items-center gap-1.5 group-hover:hidden">
        <SidebarTrafficLight indicator="idle" />
        {time !== null ? (
          <span
            className={cn(
              "text-ui-sm font-normal",
              active
                ? "text-m3-on-secondary-container/80"
                : "text-foreground-subtle",
            )}
          >
            {time}
          </span>
        ) : (
          <span className="size-4" />
        )}
      </span>
    ) : null;

  return (
    <SessionListRow
      title={title}
      active={active}
      onOpen={onOpen}
      state={state}
      time={idle ? time : null}
      drag={drag}
      dropEdge={dropEdge}
      badge={badge}
      actions={actions}
      {...rest}
    />
  );
}

export type SidebarArchivedSessionRowProps = Omit<
  RowButtonProps,
  "onClick" | "className" | "title" | "children"
> & {
  title: string;
  active: boolean;
  time: string | null;
  badge?: TaskBadge | null;
  onOpen: () => void;
  onUnarchive: () => void;
  onDelete: () => void;
};

/**
 * Reusable sidebar row for an archived session (shared by Spaces and Chat).
 *
 * Aligns flush with active session rows (no leading spacer), shows the relative
 * recency timestamp on the right, and reveals Unarchive + Delete (outermost,
 * destructive) on hover.
 */
export function SidebarArchivedSessionRow({
  title,
  active,
  time,
  badge = null,
  onOpen,
  onUnarchive,
  onDelete,
  ...rest
}: SidebarArchivedSessionRowProps) {
  return (
    <SessionListRow
      title={title}
      active={active}
      time={time}
      onOpen={onOpen}
      badge={badge}
      {...rest}
      actions={
        <>
          <Button
            type="button"
            draggable={false}
            variant="ghost"
            size="icon-sm"
            title="Unarchive"
            aria-label={`Unarchive ${title}`}
            onClick={(e) => {
              e.stopPropagation();
              onUnarchive();
            }}
            className={cn(ROW_HOVER_ACTION, SESSION_ROW_ACTION_ROW)}
          >
            <ArchiveXIcon className="size-4" />
          </Button>
          <Button
            type="button"
            draggable={false}
            variant="ghost"
            size="icon-sm"
            title="Delete"
            aria-label={`Delete ${title}`}
            onClick={(e) => {
              e.stopPropagation();
              onDelete();
            }}
            className={cn(ROW_HOVER_ACTION, SESSION_ROW_ACTION_ROW)}
          >
            <Trash2Icon className="size-4" />
          </Button>
        </>
      }
    />
  );
}
