import { useState } from "react";
import { ChevronDownIcon, ClipboardListIcon, FileTextIcon } from "lucide-react";
import type { ParsedTaskBlock } from "../../lib/taskPrompt";
import { AgentMarkdown } from "../AgentMarkdown";
import { cn } from "../lib/utils";

function formatStageLabel(slug: string): string {
  return slug.replace(/[-_]+/g, " ");
}

/**
 * Rich card representation of a `<task …>…</task>` launch block attached to a
 * user's opening message when starting a Session from a Task card.
 *
 * Displays the title, stage badge, and optional artifact chips in a clean
 * header on the shared `bg-composer` surface (matching `user-band` directly
 * above it), with the markdown body collapsed by default and expandable on
 * click so long briefs stay tidy.
 */
export function TaskPromptCard({ task }: { task: ParsedTaskBlock }) {
  const hasBody = task.body.length > 0;
  const [open, setOpen] = useState(false);

  const headerInner = (
    <>
      <span className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-md bg-primary/12 text-primary">
        <ClipboardListIcon className="size-3.5" aria-hidden="true" />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <span
          data-testid="task-prompt-title"
          className="text-ui-base font-medium leading-snug text-foreground"
        >
          {task.title}
        </span>
        {(task.stage !== "" || task.artifacts.length > 0) && (
          <div className="flex flex-wrap items-center gap-1.5">
            {task.stage !== "" && (
              <span
                data-testid="task-prompt-stage"
                className="inline-flex items-center rounded-md border border-border/50 bg-chat/60 px-1.5 py-0.5 text-ui-xs font-medium capitalize text-foreground-subtle"
              >
                {formatStageLabel(task.stage)}
              </span>
            )}
            {task.artifacts.map((key) => (
              <span
                key={key}
                data-testid="task-prompt-artifact"
                className="inline-flex items-center gap-1 rounded-md border border-border/50 bg-chat/60 px-1.5 py-0.5 font-mono text-ui-xs text-foreground-subtle"
              >
                <FileTextIcon className="size-3 shrink-0 text-foreground-subtlest" aria-hidden="true" />
                {key}
              </span>
            ))}
          </div>
        )}
      </div>
      {hasBody && (
        <ChevronDownIcon
          aria-hidden="true"
          className={cn(
            "mt-1 size-4 shrink-0 text-foreground-subtle transition-transform duration-150",
            open ? "rotate-0" : "-rotate-90",
          )}
        />
      )}
    </>
  );

  return (
    <div
      data-testid="task-prompt-card"
      className="overflow-hidden rounded-xl bg-composer"
    >
      {hasBody ? (
        <button
          type="button"
          onClick={() => setOpen((prev) => !prev)}
          aria-expanded={open}
          className={cn(
            "flex w-full items-start gap-2.5 px-3.5 py-2.5 text-left transition-colors hover:bg-surface-hover focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
            open && "border-b border-border/50",
          )}
        >
          {headerInner}
        </button>
      ) : (
        <div className="flex items-start gap-2.5 px-3.5 py-2.5">
          {headerInner}
        </div>
      )}
      {hasBody && open && (
        <div
          data-testid="task-prompt-body"
          className="px-3.5 py-3 text-foreground"
        >
          <AgentMarkdown text={task.body} />
        </div>
      )}
    </div>
  );
}
