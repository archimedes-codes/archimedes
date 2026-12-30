import { useState } from "react";
import { ListTodoIcon, PlusIcon, WorkflowIcon } from "lucide-react";
import { cn } from "@/components/lib/utils";

// Match the order, labels and glyphs of the commands in SpacesList.
const concepts = [
  {
    name: "Workflows",
    icon: WorkflowIcon,
    title: "Set up how work moves",
    detail:
      "Open the workflow canvas to connect stages on your board. Choose which stages start an agent and which wait for you.",
  },
  {
    name: "Tasks",
    icon: ListTodoIcon,
    title: "Track a piece of work",
    detail:
      "Open the board and create a card for a bug or feature. The card keeps the goal, linked sessions and plans together as work progresses.",
  },
  {
    name: "New Session",
    icon: PlusIcon,
    title: "Start a conversation",
    detail:
      "Ask an agent a question or give it a job in the current Space. Choose Save Session to keep the conversation in the sidebar and return to it later.",
  },
];

export default function OnboardingWorkspaceStep() {
  const [active, setActive] = useState(concepts[2]!);
  return (
    <>
      <p>
        Open a project folder as a Space using the + in the tab bar. Each Space
        has its own sidebar. Select a command below to see what it does.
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
          <h3 className="m3-title-medium-emph">{active.title}</h3>
          <p className="text-ui-base leading-6">{active.detail}</p>
        </div>
      </div>
    </>
  );
}
