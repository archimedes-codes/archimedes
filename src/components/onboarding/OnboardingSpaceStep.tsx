import { useRef, useState, type ReactElement } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { CheckCircle2Icon, FolderOpenIcon } from "lucide-react";
import {
  sendPrompt,
  spaceForPath,
  startSession,
  type SpaceCheck,
} from "@/lib/tauri";
import { basenameOfPath } from "@/lib/paths";
import { describeIpcError } from "@/lib/ipcError";
import {
  buildSpaceIntroPrompt,
  DEFAULT_WORKFLOW_DOCUMENT,
} from "@/lib/onboarding";
import { useSessions } from "@/store/sessions";
import { useOnboarding } from "@/store/onboarding";
import { applyWorkflowToSpace, useWorkflows } from "@/store/workflows";
import { useAsyncAction } from "@/hooks/useAsyncAction";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { IpcErrorLine } from "@/components/IpcErrorLine";
import { cn } from "@/components/lib/utils";

interface OnboardingSpaceStepProps {
  onCleanupSkillsSpace: () => Promise<void>;
  onComplete: () => void;
  hasModel: boolean;
  onOpening: (busy: boolean) => void;
}

export default function OnboardingSpaceStep({
  onCleanupSkillsSpace,
  onComplete,
  hasModel,
  onOpening,
}: OnboardingSpaceStepProps): ReactElement {
  const existingSpaces = useSessions((s) => s.spaces);
  const addSession = useSessions((s) => s.addSession);
  const addSpace = useSessions((s) => s.addSpace);
  const applyDefaultWorkflow = useOnboarding((s) => s.applyDefaultWorkflow);
  const pendingWorkflowSpace = useOnboarding((s) => s.pendingWorkflowSpace);
  const setPendingWorkflowSpace = useOnboarding(
    (s) => s.setPendingWorkflowSpace,
  );
  const skillsSessionCwd = useOnboarding((s) => s.skillsSessionCwd);
  const skillsSpaceExistedBefore = useOnboarding(
    (s) => s.skillsSpaceExistedBefore,
  );
  const introducedSpaces = useOnboarding((s) => s.introducedSpaces);
  const markSpaceIntroduced = useOnboarding((s) => s.markSpaceIntroduced);
  const dismiss = useOnboarding((s) => s.dismiss);

  const [cwd, setCwd] = useState("");
  const [check, setCheck] = useState<SpaceCheck | null>(null);
  const [folderError, setFolderError] = useState<string | null>(null);
  const { busy, error, run, clearError } = useAsyncAction({ guard: true });
  const [intro, setIntro] = useState(true);
  const setWorkflow = useOnboarding((s) => s.setApplyDefaultWorkflow);
  const checkVersion = useRef(0);
  // A board write may fail after the Space session already exists. Retry the
  // write in that session, never create a second one for the same folder.
  const pending = useRef<Awaited<ReturnType<typeof startSession>> | null>(null);

  // Filter out the temporary `~/.agents` space created by the starter kit if it didn't
  // exist before onboarding.
  const selectableExistingSpaces = existingSpaces.filter(
    (space) =>
      skillsSpaceExistedBefore ||
      skillsSessionCwd === null ||
      space.path !== skillsSessionCwd,
  );

  const changeCwd = (next: string) => {
    const version = ++checkVersion.current;
    clearError();
    setCwd(next);
    setCheck(null);
    setFolderError(null);
    if (!next.trim()) return;
    void spaceForPath(next.trim())
      .then((result) => {
        if (version === checkVersion.current) setCheck(result);
      })
      .catch((err) => {
        if (version === checkVersion.current)
          setFolderError(describeIpcError(err));
      });
  };

  const pickDirectory = async () => {
    try {
      const selected = await open({ directory: true, multiple: false });
      if (typeof selected === "string") changeCwd(selected);
    } catch {
      // Outside Tauri (unit tests / plain browser) the dialog plugin is unavailable.
    }
  };

  const resolvedPath = check?.canonicalPath ?? cwd.trim();
  const alreadyIntroduced =
    resolvedPath !== "" && introducedSpaces.includes(resolvedPath);
  const isPendingWorkflowRetry =
    check !== null && pendingWorkflowSpace === check.canonicalPath;
  const hasExistingBoard =
    check !== null &&
    (check.isSpace || check.hasBoard === true) &&
    !isPendingWorkflowRetry;

  const openFirstSpace = () => {
    if (!check || busy) return Promise.resolve();
    const shouldApplyWorkflow = applyDefaultWorkflow && !hasExistingBoard;
    onOpening(true);
    return run(async () => {
      await onCleanupSkillsSpace();
      if (shouldApplyWorkflow) {
        // Record the unfinished workflow BEFORE `startSession` registers the
        // Space so a retry after failure (or retyping/reopening setup) still
        // finishes applying it instead of treating the folder as existing.
        setPendingWorkflowSpace(check.canonicalPath);
      } else if (isPendingWorkflowRetry && !applyDefaultWorkflow) {
        setPendingWorkflowSpace(null);
      }

      let info = pending.current;
      if (!info || info.cwd !== check.canonicalPath) {
        info = await startSession(check.canonicalPath);
        pending.current = info;
        addSession(info);
        addSpace(info.cwd);
      }

      // Applying a workflow replaces stages and can move cards. Never replace
      // an existing project's board (including a previously closed Space's
      // persisted board) simply because setup was run again.
      if (shouldApplyWorkflow) {
        try {
          await applyWorkflowToSpace(info.cwd, DEFAULT_WORKFLOW_DOCUMENT);
        } catch (err) {
          throw new Error(
            `Could not finish applying the workflow. Retry or uncheck it to continue. ${describeIpcError(err)}`,
          );
        }
        setPendingWorkflowSpace(null);
        const library = useWorkflows.getState();
        if (
          !library.presets.some(
            (p) =>
              p.name.toLowerCase() ===
              DEFAULT_WORKFLOW_DOCUMENT.name.toLowerCase(),
          )
        ) {
          library.savePreset(
            DEFAULT_WORKFLOW_DOCUMENT.name,
            DEFAULT_WORKFLOW_DOCUMENT,
          );
        }
      }

      if (
        intro &&
        hasModel &&
        !useOnboarding.getState().hasIntroducedSpace(info.cwd)
      ) {
        const spaceName = basenameOfPath(info.cwd) || info.cwd;
        const prompt = buildSpaceIntroPrompt(spaceName);
        const sessions = useSessions.getState();
        sessions.addUserMessage(info.sessionId, prompt);
        sessions.beginTurn(info.sessionId);
        void sendPrompt(info.sessionId, prompt)
          .then((reason) => {
            if (reason === "end_turn") markSpaceIntroduced(info.cwd);
            useSessions.getState().turnCompleted(info.sessionId, reason);
          })
          .catch((err) => {
            useSessions.getState().turnCompleted(info.sessionId, "end_turn");
            useSessions
              .getState()
              .addSystemLine(info.sessionId, describeIpcError(err));
          });
      }

      dismiss();
      onComplete();
    }).finally(() => onOpening(false));
  };

  return (
    <div className="space-y-6" data-testid="onboarding-step-space">
      <p>
        Choose a project folder or an empty folder for a new project. Open more
        Spaces anytime with the + button in the tab bar.
      </p>

      {/* Picker card */}
      <div className="space-y-4 rounded-2xl bg-m3-surface-low p-5">
        <label className="flex flex-col gap-1.5 text-ui-base font-medium text-foreground">
          Which folder would you like to open first?
          <div className="flex gap-2">
            <Input
              disabled={busy}
              value={cwd}
              onChange={(e) => changeCwd(e.target.value)}
              placeholder="/path/to/your/project"
              aria-label="Space folder path"
              className="flex-1 font-normal"
            />
            <Button
              type="button"
              disabled={busy}
              variant="outline"
              onClick={() => void pickDirectory()}
            >
              Browse…
            </Button>
          </div>
          {folderError && <IpcErrorLine error={folderError} />}
        </label>

        {selectableExistingSpaces.length > 0 && (
          <div className="space-y-1.5">
            <div className="text-ui-sm text-foreground-subtle">
              Or pick an open Space:
            </div>
            <div className="flex flex-wrap gap-1.5">
              {selectableExistingSpaces.map((space) => {
                const selected = cwd.trim() === space.path;
                return (
                  <button
                    disabled={busy}
                    key={space.path}
                    type="button"
                    onClick={() => changeCwd(space.path)}
                    className={cn(
                      "rounded-md border px-2.5 py-1 text-ui-sm transition-colors",
                      selected
                        ? "border-primary bg-primary/10 text-foreground"
                        : "border-card-border bg-panel text-foreground-subtle hover:text-foreground",
                    )}
                  >
                    {basenameOfPath(space.path) || space.path}
                  </button>
                );
              })}
            </div>
          </div>
        )}

        <div className="space-y-3 text-ui-base">
          {hasExistingBoard ? (
            <p>Keeping the existing Space’s board and workflow.</p>
          ) : (
            <label className="flex min-h-12 items-center gap-3">
              <input
                className="size-5 shrink-0 accent-primary"
                type="checkbox"
                disabled={busy}
                checked={applyDefaultWorkflow}
                onChange={(event) => setWorkflow(event.target.checked)}
              />
              Apply the Default workflow to this new Space. Automated stages use
              the starter kit.
            </label>
          )}
          {alreadyIntroduced ? (
            <p className="flex items-center gap-2">
              <CheckCircle2Icon className="size-5" />
              The introduction already ran in this folder. Opening a fresh
              session.
            </p>
          ) : hasModel ? (
            <label className="flex min-h-12 items-center gap-3">
              <input
                className="size-5 shrink-0 accent-primary"
                type="checkbox"
                disabled={busy}
                checked={intro}
                onChange={(event) => setIntro(event.target.checked)}
              />
              Run $space-onboarding to explore this project using your model.
              Project content may be shared with your provider.
            </label>
          ) : (
            <p>
              Choose a model to run the project introduction. Otherwise the
              Space opens without an agent prompt.
            </p>
          )}
        </div>

        {error && <IpcErrorLine error={error} />}

        <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
          <Button
            type="button"
            className="h-12 px-5 m3-label-large-emph"
            disabled={busy || !check}
            onClick={() => void openFirstSpace()}
          >
            <FolderOpenIcon className="size-4" aria-hidden="true" />
            {busy ? "Opening Space…" : "Open Space & get started"}
          </Button>
          <span className="text-ui-sm text-foreground-subtle">
            You can also skip and open a Space later.
          </span>
        </div>
      </div>
    </div>
  );
}
