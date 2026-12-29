import { useState, type ReactElement } from "react";
import {
  ExternalLinkIcon,
  MessageSquarePlusIcon,
  SparklesIcon,
} from "lucide-react";
import {
  ensureAgentsDir,
  externalOpen,
  sendPrompt,
  startSession,
} from "@/lib/tauri";
import {
  buildSkillsWalkthroughPrompt,
  DEFAULT_SKILLS_REPO_URL,
} from "@/lib/onboarding";
import { describeIpcError } from "@/lib/ipcError";
import { useSessions } from "@/store/sessions";
import { useOnboarding } from "@/store/onboarding";
import ChatStream from "@/components/ChatStream";
import { IpcErrorLine } from "@/components/IpcErrorLine";
import { Button } from "@/components/ui/button";

interface OnboardingSkillsStepProps {
  onStarting: (busy: boolean) => void;
  hasModel: boolean;
  onGoToModel: () => void;
}

export default function OnboardingSkillsStep({
  onStarting,
  hasModel,
  onGoToModel,
}: OnboardingSkillsStepProps): ReactElement {
  const skillsSessionId = useOnboarding((s) => s.skillsSessionId);
  const setSkillsSession = useOnboarding((s) => s.setSkillsSession);
  const activeSessionId = useSessions((s) => s.activeSessionId);
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const launchWalkthrough = async () => {
    if (starting) return;
    onStarting(true);
    setStarting(true);
    setError(null);
    try {
      const agentsDir = await ensureAgentsDir();
      const existedBefore = useSessions
        .getState()
        .spaces.some((space) => space.path === agentsDir);
      const info = await startSession(agentsDir);
      const sessions = useSessions.getState();
      sessions.addSession(info);
      sessions.addSpace(info.cwd);
      setSkillsSession(info.sessionId, info.cwd, existedBefore);

      const prompt = buildSkillsWalkthroughPrompt();
      sessions.addUserMessage(info.sessionId, prompt);
      sessions.beginTurn(info.sessionId);
      void sendPrompt(info.sessionId, prompt)
        .then((reason) => {
          useSessions.getState().turnCompleted(info.sessionId, reason);
        })
        .catch((err) => {
          useSessions.getState().turnCompleted(info.sessionId, "end_turn");
          useSessions
            .getState()
            .addSystemLine(info.sessionId, describeIpcError(err));
        });
    } catch (err) {
      setError(describeIpcError(err));
    } finally {
      onStarting(false);
      setStarting(false);
    }
  };

  const working = useSessions(
    (s) => !!skillsSessionId && !!s.inTurn[skillsSessionId],
  );
  const showingLiveChat =
    skillsSessionId !== null && activeSessionId === skillsSessionId;

  return (
    <div
      className="flex min-h-0 flex-1 flex-col gap-4"
      data-testid="onboarding-step-skills"
    >
      <div className="shrink-0 space-y-1.5">
        <a
          href={DEFAULT_SKILLS_REPO_URL}
          onClick={(e) => {
            e.preventDefault();
            void externalOpen(DEFAULT_SKILLS_REPO_URL);
          }}
          className="inline-flex items-center gap-1.5 text-ui-sm text-primary underline"
        >
          github.com/archimedes-codes/workflows
          <ExternalLinkIcon className="size-3.5" aria-hidden="true" />
        </a>
        <p className="text-ui-base leading-6 text-foreground-subtle">
          Start a guided chat with the built-in setup skill. The agent will
          fetch the starter kit of{" "}
          <span className="font-mono text-foreground">$skills</span>,{" "}
          <span className="font-mono text-foreground">@agents</span>, and{" "}
          <span className="font-mono text-foreground">workflows</span> into{" "}
          <span className="font-mono text-foreground">~/.agents</span> and walk
          you through what each one does.
        </p>
      </div>

      {showingLiveChat ? (
        <div
          className="flex min-h-[380px] flex-1 flex-col overflow-hidden rounded-xl border border-card-border bg-chat"
          data-testid="onboarding-skills-chat"
        >
          <p
            role="status"
            className="m3-label-large bg-m3-tertiary-container px-4 py-2 text-m3-on-tertiary-container"
          >
            {working
              ? "Walkthrough in progress. Check the chat for questions or press Esc to stop."
              : "Turn finished. Review the chat for installation results before continuing."}
          </p>
          <ChatStream />
        </div>
      ) : (
        <div className="flex flex-1 flex-col items-start justify-center gap-4 rounded-2xl bg-m3-surface-low p-5">
          <div className="flex items-start gap-3">
            <div className="flex size-10 shrink-0 items-center justify-center rounded-full bg-m3-tertiary-container text-m3-on-tertiary-container">
              <SparklesIcon className="size-5" aria-hidden="true" />
            </div>
            <div className="space-y-1">
              <div className="text-ui-base font-medium text-foreground">
                Archimedes starter kit
              </div>
              <p className="text-ui-sm leading-5 text-foreground-subtle">
                Skills like <code>$research</code> give an agent instructions.
                Specialized agents handle delegated work. Workflows connect
                those skills to stages on your board.
              </p>
            </div>
          </div>

          {!hasModel && (
            <div className="flex w-full flex-wrap items-center justify-between gap-2 rounded-lg border border-card-border bg-panel px-3.5 py-2.5 text-ui-sm text-foreground-subtle">
              <span>Choose a supported model to run the walkthrough.</span>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={onGoToModel}
              >
                Choose model
              </Button>
            </div>
          )}

          {error && <IpcErrorLine error={error} />}

          <div className="flex flex-wrap items-center gap-2.5">
            <Button
              type="button"
              className="min-h-12 h-auto whitespace-normal px-4 m3-label-large-emph"
              disabled={starting || !hasModel}
              onClick={() => void launchWalkthrough()}
            >
              <MessageSquarePlusIcon className="size-4" aria-hidden="true" />
              {starting
                ? "Starting walkthrough…"
                : "Start skills, agents & workflows walkthrough"}
            </Button>
            <span className="text-ui-sm text-foreground-subtle">
              You can also install the starter kit later.
            </span>
          </div>
        </div>
      )}
    </div>
  );
}
