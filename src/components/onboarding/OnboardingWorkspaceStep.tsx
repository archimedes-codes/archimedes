import { useState } from "react";
import { FolderOpen, NotebookPen, Kanban, MessagesSquare } from "lucide-react";
import { cn } from "@/components/lib/utils";

const concepts = [
  {
    name: "Space",
    icon: FolderOpen,
    example: "My project",
    detail:
      "Open a folder as a Space. It keeps your sessions, tasks and workflow together for that project.",
  },
  {
    name: "Scratchpad",
    icon: NotebookPen,
    example: "What would dark mode involve?",
    detail:
      "Explore ideas before creating a task. This conversation stays with the Space. Use Save Session to keep it in your session list.",
  },
  {
    name: "Task Board",
    icon: Kanban,
    example: "Add dark mode",
    detail:
      "Capture the goal on a card. Each stage can start a different agent session, with research and plans attached to the task.",
  },
  {
    name: "Session",
    icon: MessagesSquare,
    example: "Review theme changes",
    detail:
      "Work with an agent on a specific goal. Reopen the session from the sidebar to pick up where you left off.",
  },
];

export default function OnboardingWorkspaceStep() {
  const [active, setActive] = useState(concepts[0]!);
  return (
    <>
      <p>
        Explore a sample project. Select an area to see how it works without
        opening files or starting an agent.
      </p>
      <div className="grid gap-4 rounded-[var(--m3-shape-xl)] bg-m3-surface-low p-4 sm:grid-cols-[12rem_1fr]">
        <div
          className="flex flex-col gap-1"
          role="group"
          aria-label="Workspace preview"
        >
          {concepts.map((item) => (
            <button
              type="button"
              key={item.name}
              aria-pressed={item === active}
              onClick={() => setActive(item)}
              className={cn(
                "m3-morph-pill flex min-h-12 items-center gap-3 rounded-full px-4",
                item === active
                  ? "m3-label-large-emph bg-m3-secondary-container text-m3-on-secondary-container"
                  : "m3-label-large hover:bg-hover",
              )}
            >
              <item.icon aria-hidden="true" className="size-5" />
              {item.name}
            </button>
          ))}
        </div>
        <div
          aria-live="polite"
          className="space-y-3 rounded-xl bg-background p-5"
        >
          <active.icon aria-hidden="true" className="size-8 text-primary" />
          <h3 className="m3-title-medium-emph">{active.example}</h3>
          <p className="text-ui-base leading-6">{active.detail}</p>
        </div>
      </div>
    </>
  );
}
