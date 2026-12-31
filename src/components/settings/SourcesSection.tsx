import { useEffect, useRef, useState, type ReactElement } from "react";
import {
  ChevronRightIcon,
  ExternalLinkIcon,
  GitBranchIcon,
  GitCommitHorizontalIcon,
  PlusIcon,
  RefreshCwIcon,
  SparklesIcon,
  TrashIcon,
} from "lucide-react";
import {
  externalOpen,
  installSkillRemote,
  listSkillRemotes,
  removeSkillRemote,
  updateSkillRemote,
  type SkillRemoteDto,
} from "@/lib/tauri";
import { describeIpcError } from "@/lib/ipcError";
import { MutedCaption } from "@/components/MutedCaption";
import { clearAgentCatalogCache } from "@/hooks/useAgentCatalog";
import { useSettingsNavigation } from "@/store/settingsNavigation";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { IpcErrorLine } from "@/components/IpcErrorLine";
import { cn } from "@/components/lib/utils";
import { SettingsGroupCard } from "./primitives";
import {
  SettingsPageHeader,
  SettingsSplitView,
} from "./SettingsLayout";
import { SECTION_HEADERS } from "./settingsSections";
import { AddSourceDialog } from "./AddSourceDialog";
import {
  agentDisplayName,
  formatRemoteSummary,
  formatRemoteUpdated,
  isHttpUrl,
  OFFICIAL_KIT_NAME,
  OFFICIAL_KIT_URL,
  officialKitIdentity,
} from "./sourceHelpers";

export interface SourcesSectionProps {
  /** Called after install/update/remove so sibling caches stay fresh. */
  onMutated?: () => void | Promise<void>;
}

/**
 * Settings → Sources: single management home for Git repositories providing
 * skills, agents, and workflows. Replaces the duplicated Git managers that
 * previously sat on top of both Agents and Skills.
 */
export default function SourcesSection({
  onMutated,
}: SourcesSectionProps): ReactElement {
  const focusTarget = useSettingsNavigation((s) => s.focusTarget);
  const clearFocusTarget = useSettingsNavigation((s) => s.clearFocusTarget);
  const lastHandledTokenRef = useRef<number | null>(null);
  const [remotes, setRemotes] = useState<SkillRemoteDto[]>([]);
  const [loading, setLoading] = useState(true);
  const [listFailed, setListFailed] = useState(false);

  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
  const [addOpen, setAddOpen] = useState(false);

  const [installing, setInstalling] = useState(false);
  const [updatingIds, setUpdatingIds] = useState<Record<string, boolean>>({});
  const [updatingAll, setUpdatingAll] = useState(false);
  const [removingId, setRemovingId] = useState<string | null>(null);

  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    listSkillRemotes()
      .then((list) => {
        if (cancelled) return;
        setRemotes(list);
        setListFailed(false);
        setLoading(false);
      })
      .catch((err) => {
        if (cancelled) return;
        setListFailed(true);
        setError(describeIpcError(err));
        setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  // Honor search / cross-section jump target (e.g. "View in Sources" from Skills).
  useEffect(() => {
    if (focusTarget?.section !== "sources" || !focusTarget.itemId) return;
    if (lastHandledTokenRef.current === focusTarget.token) return;
    const match = remotes.find(
      (r) => r.id === focusTarget.itemId || r.name === focusTarget.itemId,
    );
    if (match) {
      lastHandledTokenRef.current = focusTarget.token;
      setSelectedId(match.id);
      setMobileDetailOpen(true);
      if (!focusTarget.controlId) {
        clearFocusTarget();
      }
    }
  }, [focusTarget, remotes, clearFocusTarget]);

  const activeRemote =
    remotes.find((r) => r.id === selectedId) ?? remotes[0] ?? null;

  const notifyMutated = async () => {
    clearAgentCatalogCache();
    await onMutated?.();
  };

  const installFrom = async (
    targetUrl: string,
    targetBranch?: string,
  ): Promise<boolean> => {
    if (installing || targetUrl.trim() === "") return false;
    setInstalling(true);
    setError(null);
    setNotice(null);
    try {
      const created = await installSkillRemote(
        targetUrl.trim(),
        targetBranch?.trim() || null,
      );
      setRemotes((prev) => [...prev, created]);
      setSelectedId(created.id);
      setMobileDetailOpen(true);
      setListFailed(false);
      setNotice(
        `Installed ${formatRemoteSummary(created)} from ${created.name}.`,
      );
      await notifyMutated();
      return true;
    } catch (err) {
      setError(describeIpcError(err));
      return false;
    } finally {
      setInstalling(false);
    }
  };

  const handleUpdateOne = async (remote: SkillRemoteDto) => {
    if (updatingIds[remote.id] || updatingAll) return;
    setUpdatingIds((prev) => ({ ...prev, [remote.id]: true }));
    setError(null);
    setNotice(null);
    try {
      const updated = await updateSkillRemote(remote.id);
      setRemotes((prev) =>
        prev.map((item) => (item.id === updated.id ? updated : item)),
      );
      setListFailed(false);
      setNotice(
        `Updated ${updated.name} (${formatRemoteSummary(updated)}${updated.commit ? ` · ${updated.commit}` : ""}).`,
      );
      await notifyMutated();
    } catch (err) {
      setError(describeIpcError(err));
    } finally {
      setUpdatingIds((prev) => ({ ...prev, [remote.id]: false }));
    }
  };

  const handleUpdateAll = async () => {
    if (updatingAll || remotes.length === 0) return;
    setUpdatingAll(true);
    setError(null);
    setNotice(null);
    const failed: string[] = [];
    let updatedCount = 0;
    for (const remote of remotes) {
      setUpdatingIds((prev) => ({ ...prev, [remote.id]: true }));
      try {
        const updated = await updateSkillRemote(remote.id);
        setRemotes((prev) =>
          prev.map((item) => (item.id === updated.id ? updated : item)),
        );
        updatedCount += 1;
      } catch (err) {
        failed.push(`${remote.name}: ${describeIpcError(err)}`);
      } finally {
        setUpdatingIds((prev) => ({ ...prev, [remote.id]: false }));
      }
    }
    await notifyMutated();
    setUpdatingAll(false);
    if (failed.length > 0) {
      setError(failed.join("; "));
    } else {
      setNotice(
        `Updated ${updatedCount} ${updatedCount === 1 ? "source" : "sources"}.`,
      );
    }
  };

  const handleRemove = async (remote: SkillRemoteDto) => {
    if (removingId !== null) return;
    setRemovingId(remote.id);
    setError(null);
    setNotice(null);
    try {
      await removeSkillRemote(remote.id);
      setRemotes((prev) => prev.filter((item) => item.id !== remote.id));
      if (selectedId === remote.id) {
        setSelectedId(null);
        setMobileDetailOpen(false);
      }
      setListFailed(false);
      setNotice(`Removed ${remote.name}.`);
      await notifyMutated();
    } catch (err) {
      setError(describeIpcError(err));
    } finally {
      setRemovingId(null);
    }
  };

  const hasOfficialKit = remotes.some(
    (r) => officialKitIdentity(r.url) !== null,
  );
  const officialIdentities = remotes
    .map((r) => officialKitIdentity(r.url))
    .filter((i): i is "canonical" | "legacy" => i !== null);
  const dualOfficialConflict =
    officialIdentities.includes("canonical") &&
    officialIdentities.includes("legacy");

  return (
    <div className="space-y-5" data-testid="sources-section">
      <SettingsPageHeader
        title={SECTION_HEADERS.sources.title}
        subtitle={SECTION_HEADERS.sources.subtitle}
        actions={
          <>
            {remotes.length > 0 ? (
              <Button
                type="button"
                variant="outline"
                disabled={updatingAll}
                onClick={() => void handleUpdateAll()}
              >
                <RefreshCwIcon
                  className={cn("size-3.5", updatingAll && "animate-spin")}
                  aria-hidden="true"
                />
                {updatingAll ? "Updating all…" : "Update all"}
              </Button>
            ) : null}
            <Button
              type="button"
              onClick={() => {
                setError(null);
                setAddOpen(true);
              }}
            >
              <PlusIcon className="size-4" aria-hidden="true" />
              Add source
            </Button>
          </>
        }
      />

      {dualOfficialConflict ? (
        <div
          role="alert"
          data-testid="dual-official-kit-conflict"
          className="rounded-2xl border border-destructive bg-panel px-4 py-3 text-ui-sm text-destructive"
        >
          Both the legacy official kit (archimedes-codes/skills) and the
          canonical official kit (archimedes-codes/workflows) are installed as
          separate sources. Remove one before updating — Archimedes does not
          merge them automatically.
        </div>
      ) : null}

      {error && !addOpen ? <IpcErrorLine error={error} /> : null}
      {notice && !error ? (
        <div role="status" className="text-ui-sm text-foreground-subtle">
          {notice}
        </div>
      ) : null}

      {loading ? (
        <SettingsGroupCard>
          <div className="px-5 py-6 text-ui-sm text-foreground-subtle">
            Loading sources…
          </div>
        </SettingsGroupCard>
      ) : remotes.length === 0 ? (
        <SettingsGroupCard>
          <div className="flex flex-col items-start gap-4 px-6 py-7">
            <div>
              <div className="m3-title-small-emph text-foreground">
                {listFailed
                  ? "Could not load Git sources"
                  : "No Git sources installed"}
              </div>
              <p className="mt-1 text-ui-sm text-foreground-subtle">
                {listFailed
                  ? "Fix the error above or try adding a repository directly."
                  : "Connect a Git repository to sync skills, agent definitions, and workflows."}
              </p>
            </div>
            {!listFailed && !hasOfficialKit ? (
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  variant="tonal"
                  disabled={installing}
                  onClick={() => void installFrom(OFFICIAL_KIT_URL)}
                >
                  <SparklesIcon className="size-3.5" aria-hidden="true" />
                  Install starter kit ({OFFICIAL_KIT_NAME})
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => setAddOpen(true)}
                >
                  Add custom repository
                </Button>
              </div>
            ) : null}
          </div>
        </SettingsGroupCard>
      ) : (
        <SettingsSplitView
          hasSelection={mobileDetailOpen && activeRemote !== null}
          onBack={() => setMobileDetailOpen(false)}
          backLabel="All sources"
          listWidthClass="md:w-[320px] lg:w-[360px]"
          list={
            <div className="flex flex-col divide-y divide-m3-outline-variant/60">
              {remotes.map((remote) => {
                const isSelected = activeRemote?.id === remote.id;
                const updatedLabel = formatRemoteUpdated(remote.updatedAt);
                return (
                  <button
                    key={remote.id}
                    type="button"
                    data-testid={`skill-remote-${remote.id}`}
                    aria-pressed={isSelected}
                    onClick={() => {
                      setSelectedId(remote.id);
                      setMobileDetailOpen(true);
                    }}
                    className={cn(
                      "relative flex w-full items-center justify-between gap-3 px-4 py-3.5 text-left transition-colors",
                      isSelected
                        ? "bg-m3-secondary-container/70 text-m3-on-secondary-container"
                        : "text-foreground hover:bg-surface-hover",
                    )}
                  >
                    {isSelected ? (
                      <span
                        aria-hidden="true"
                        className="absolute inset-y-2 left-0 w-1 rounded-r-full bg-primary"
                      />
                    ) : null}
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span
                          aria-hidden="true"
                          className="size-2 shrink-0 rounded-full bg-success"
                        />
                        <span className="truncate text-ui-base font-medium">
                          {remote.name}
                        </span>
                      </div>
                      <div className="mt-1 pl-4 text-ui-xs text-foreground-subtle">
                        {formatRemoteSummary(remote)}
                      </div>
                      {updatedLabel ? (
                        <MutedCaption as="div" className="mt-0.5 pl-4">
                          {updatedLabel}
                        </MutedCaption>
                      ) : null}
                    </div>
                    <ChevronRightIcon
                      className="size-4 shrink-0 text-foreground-subtlest"
                      aria-hidden="true"
                    />
                  </button>
                );
              })}
            </div>
          }
          detail={
            activeRemote ? (
              <SourceDetailPane
                remote={activeRemote}
                isUpdating={Boolean(updatingIds[activeRemote.id])}
                updatingAll={updatingAll}
                isRemoving={removingId === activeRemote.id}
                onUpdate={() => void handleUpdateOne(activeRemote)}
                onRemove={() => void handleRemove(activeRemote)}
              />
            ) : null
          }
        />
      )}

      <AddSourceDialog
        open={addOpen}
        installing={installing}
        showOfficialQuickInstall={!hasOfficialKit && !listFailed}
        error={addOpen ? error : null}
        onInstall={installFrom}
        onClose={() => {
          setAddOpen(false);
          setError(null);
        }}
      />
    </div>
  );
}

function SourceDetailPane({
  remote,
  isUpdating,
  updatingAll,
  isRemoving,
  onUpdate,
  onRemove,
}: {
  remote: SkillRemoteDto;
  isUpdating: boolean;
  updatingAll: boolean;
  isRemoving: boolean;
  onUpdate: () => void;
  onRemove: () => void;
}): ReactElement {
  const updatedLabel = formatRemoteUpdated(remote.updatedAt);

  return (
    <div className="flex flex-1 flex-col gap-6 p-6">
      <div className="flex flex-wrap items-start justify-between gap-4 border-b border-m3-outline-variant/80 pb-4">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            {isHttpUrl(remote.url) ? (
              <a
                href={remote.url}
                onClick={(e) => {
                  e.preventDefault();
                  void externalOpen(remote.url);
                }}
                className="inline-flex items-center gap-1.5 m3-title-medium-emph text-foreground hover:underline"
              >
                <span className="truncate">{remote.name}</span>
                <ExternalLinkIcon
                  className="size-3.5 shrink-0 text-foreground-subtle"
                  aria-hidden="true"
                />
              </a>
            ) : (
              <h2 className="m3-title-medium-emph truncate text-foreground">
                {remote.name}
              </h2>
            )}
          </div>
          <p className="mt-1 text-ui-xs text-foreground-subtle">
            {formatRemoteSummary(remote)}
            {updatedLabel ? ` · ${updatedLabel}` : ""}
          </p>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={isUpdating || updatingAll}
            aria-label={`Update ${remote.name}`}
            onClick={onUpdate}
          >
            <RefreshCwIcon
              className={cn("size-3.5", isUpdating && "animate-spin")}
              aria-hidden="true"
            />
            {isUpdating ? "Updating…" : "Update"}
          </Button>
          <AlertDialog>
            <AlertDialogTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                disabled={isRemoving || updatingAll}
                aria-label={`Remove ${remote.name}`}
              >
                <TrashIcon className="size-3.5" aria-hidden="true" />
              </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>Remove {remote.name}?</AlertDialogTitle>
                <AlertDialogDescription>
                  Removes the cloned repository and deletes the{" "}
                  {formatRemoteSummary(remote)} it installed from ~/.agents/
                  (unless another source provides them).
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel>Cancel</AlertDialogCancel>
                <AlertDialogAction onClick={onRemove}>Remove</AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
        </div>
      </div>

      {/* Repository metadata */}
      <div className="space-y-2">
        <div className="m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
          Repository
        </div>
        <dl className="grid grid-cols-1 gap-y-2 text-ui-sm sm:grid-cols-[120px_minmax(0,1fr)]">
          <dt className="text-foreground-subtle">URL</dt>
          <dd className="truncate font-mono text-ui-xs text-foreground" title={remote.url}>
            {remote.url}
          </dd>
          {remote.branch ? (
            <>
              <dt className="text-foreground-subtle">Branch</dt>
              <dd className="inline-flex items-center gap-1.5 font-mono text-ui-xs text-foreground">
                <GitBranchIcon className="size-3 text-foreground-subtle" aria-hidden="true" />
                {remote.branch}
              </dd>
            </>
          ) : null}
          {remote.commit ? (
            <>
              <dt className="text-foreground-subtle">Commit</dt>
              <dd className="inline-flex items-center gap-1.5 font-mono text-ui-xs text-foreground">
                <GitCommitHorizontalIcon className="size-3 text-foreground-subtle" aria-hidden="true" />
                {remote.commit}
              </dd>
            </>
          ) : null}
        </dl>
      </div>

      {/* Installed contents */}
      <div className="space-y-4">
        <div className="m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
          Installed content
        </div>
        {remote.installedSkills.length === 0 &&
        remote.installedAgents.length === 0 &&
        remote.installedWorkflows.length === 0 ? (
          <p className="text-ui-sm text-foreground-subtle">
            No skills, agents, or workflows detected in this repository.
          </p>
        ) : (
          <div className="space-y-4">
            {remote.installedSkills.length > 0 ? (
              <InstalledGroup
                label={`Skills (${remote.installedSkills.length})`}
                items={remote.installedSkills.map((s) => `$${s}`)}
              />
            ) : null}
            {remote.installedAgents.length > 0 ? (
              <InstalledGroup
                label={`Agents (${remote.installedAgents.length})`}
                items={remote.installedAgents.map(
                  (a) => `@${agentDisplayName(a)}`,
                )}
              />
            ) : null}
            {remote.installedWorkflows.length > 0 ? (
              <InstalledGroup
                label={`Workflows (${remote.installedWorkflows.length})`}
                items={remote.installedWorkflows}
              />
            ) : null}
          </div>
        )}
      </div>
    </div>
  );
}

function InstalledGroup({
  label,
  items,
}: {
  label: string;
  items: string[];
}): ReactElement {
  return (
    <div className="space-y-1.5">
      <div className="text-ui-xs font-medium text-foreground-subtle">
        {label}
      </div>
      <div className="flex flex-wrap gap-1.5">
        {items.map((item) => (
          <span
            key={item}
            className="rounded-md bg-surface px-2 py-0.5 font-mono text-ui-xs text-foreground"
          >
            {item}
          </span>
        ))}
      </div>
    </div>
  );
}
