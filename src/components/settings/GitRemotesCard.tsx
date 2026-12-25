import { useEffect, useState, type FormEvent, type ReactElement } from "react";
import {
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
import { Input } from "@/components/ui/input";
import { IpcErrorLine } from "@/components/IpcErrorLine";
import { MutedCaption } from "@/components/MutedCaption";
import { cn } from "@/components/lib/utils";
import {
  SettingsBadge,
  SettingsDataRow,
  SettingsGroupCard,
} from "./primitives";

const OFFICIAL_KIT_URL = "https://github.com/archimedes-codes/workflows.git";
const OFFICIAL_KIT_NAME = "archimedes-codes/workflows";

/**
 * Normalized GitHub repository identity: `host/owner/repo`, lowercased, with
 * optional `.git` suffix and trailing slash removed. Accepts HTTPS URLs and
 * SCP-style `git@github.com:owner/repo` forms, case-insensitively. Returns
 * `null` for anything that is not a GitHub URL with an exact owner/repo —
 * this mirrors the backend's `github_repo_identity` helper so the Settings
 * card classifies official remotes by the same exact rules (never by display
 * name alone or arbitrary substrings/forks).
 */
function githubRepoIdentity(url: string): string | null {
  const trimmed = url.trim();
  if (trimmed === "" || /\s/.test(trimmed)) return null;
  let host: string;
  let path: string;
  if (/^https:\/\//i.test(trimmed)) {
    const rest = trimmed.replace(/^https:\/\//i, "");
    const slash = rest.indexOf("/");
    if (slash < 0) return null;
    host = rest.slice(0, slash);
    path = rest.slice(slash + 1);
  } else {
    const colon = trimmed.indexOf(":");
    if (colon < 0) return null;
    const userHost = trimmed.slice(0, colon);
    path = trimmed.slice(colon + 1);
    if (userHost.includes("://") || path.includes("://") || userHost.includes("/")) {
      return null;
    }
    host = userHost.split("@").pop() ?? "";
    if (host === "") return null;
  }
  if (host.toLowerCase() !== "github.com") return null;
  path = path.replace(/\/+$/, "").replace(/\.git$/i, "");
  const segments = path.split("/").filter((s) => s !== "");
  if (segments.length !== 2) return null;
  const [owner, repo] = segments;
  const valid = (s: string) =>
    s !== "" && /^[A-Za-z0-9._-]+$/.test(s);
  if (!valid(owner) || !valid(repo)) return null;
  return `github.com/${owner.toLowerCase()}/${repo.toLowerCase()}`;
}

const OFFICIAL_CANONICAL_IDENTITY = githubRepoIdentity(OFFICIAL_KIT_URL)!;
const OFFICIAL_LEGACY_IDENTITY = "github.com/archimedes-codes/skills";

/** Exact official-kit identity: canonical `workflows` or legacy `skills`. */
function officialKitIdentity(url: string): "canonical" | "legacy" | null {
  const identity = githubRepoIdentity(url);
  if (identity === OFFICIAL_CANONICAL_IDENTITY) return "canonical";
  if (identity === OFFICIAL_LEGACY_IDENTITY) return "legacy";
  return null;
}

function formatSummary(remote: SkillRemoteDto): string {
  const parts: string[] = [];
  if (remote.installedSkills.length > 0) {
    parts.push(
      `${remote.installedSkills.length} ${remote.installedSkills.length === 1 ? "skill" : "skills"}`,
    );
  }
  if (remote.installedAgents.length > 0) {
    parts.push(
      `${remote.installedAgents.length} ${remote.installedAgents.length === 1 ? "agent" : "agents"}`,
    );
  }
  if (remote.installedWorkflows.length > 0) {
    parts.push(
      `${remote.installedWorkflows.length} ${remote.installedWorkflows.length === 1 ? "workflow" : "workflows"}`,
    );
  }
  return parts.length > 0 ? parts.join(" · ") : "0 items";
}

function isHttpUrl(url: string): boolean {
  return /^https?:\/\//i.test(url);
}

function formatUpdatedAt(timestampMs: number): string {
  if (!Number.isFinite(timestampMs) || timestampMs <= 0) return "";
  try {
    return new Date(timestampMs).toLocaleDateString(undefined, {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "";
  }
}

function agentDisplayName(fileName: string): string {
  return fileName.replace(/\.md$/i, "");
}

interface GitRemotesCardProps {
  /** Emphasizes skills (`$skill`) or agents (`@agent`) copy and pill ordering. */
  mode: "skills" | "agents";
  /** Called after an install, update, or remove completes so the parent catalog refreshes. */
  onMutated?: () => void | Promise<void>;
}

/**
 * Shared Git remote installer/updater card used by both Settings → Skills and
 * Settings → Agents. Both sections read/write the same remote registry so kits
 * that ship skills + agents together stay unified with zero duplicate clones.
 */
export default function GitRemotesCard({
  mode,
  onMutated,
}: GitRemotesCardProps): ReactElement {
  const [remotes, setRemotes] = useState<SkillRemoteDto[]>([]);
  const [loading, setLoading] = useState(true);
  const [listFailed, setListFailed] = useState(false);

  const [url, setUrl] = useState("");
  const [branch, setBranch] = useState("");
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
        // A genuine list failure must surface — never silently convert it to
        // an empty remote list (which would also wrongly show the
        // quick-install banner as though no remotes exist).
        setListFailed(true);
        setError(describeIpcError(err));
        setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const installFrom = async (targetUrl: string, targetBranch?: string) => {
    if (installing || targetUrl.trim() === "") return;
    setInstalling(true);
    setError(null);
    setNotice(null);
    try {
      const created = await installSkillRemote(
        targetUrl.trim(),
        targetBranch?.trim() || null,
      );
      setRemotes((prev) => [...prev, created]);
      setListFailed(false);
      setUrl("");
      setBranch("");
      setNotice(`Installed ${formatSummary(created)} from ${created.name}.`);
      await onMutated?.();
    } catch (err) {
      setError(describeIpcError(err));
    } finally {
      setInstalling(false);
    }
  };

  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    void installFrom(url, branch);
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
        `Updated ${updated.name} (${formatSummary(updated)}${updated.commit ? ` · ${updated.commit}` : ""}).`,
      );
      await onMutated?.();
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
        setListFailed(false);
        updatedCount += 1;
      } catch (err) {
        failed.push(`${remote.name}: ${describeIpcError(err)}`);
      } finally {
        setUpdatingIds((prev) => ({ ...prev, [remote.id]: false }));
      }
    }
    await onMutated?.();
    setUpdatingAll(false);
    if (failed.length > 0) {
      setError(failed.join("; "));
    } else {
      setNotice(
        `Updated ${updatedCount} ${updatedCount === 1 ? "remote" : "remotes"}.`,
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
      setListFailed(false);
      setNotice(`Removed ${remote.name}.`);
      await onMutated?.();
    } catch (err) {
      setError(describeIpcError(err));
    } finally {
      setRemovingId(null);
    }
  };

  // Exact official-kit detection by normalized GitHub URL identity — never by
  // display name alone or arbitrary substrings/forks. Both the canonical
  // `workflows` and legacy `skills` identities count as "the official kit is
  // installed" for the quick-install banner.
  const hasOfficialKit = remotes.some(
    (r) => officialKitIdentity(r.url) !== null,
  );

  // Dual legacy+canonical official rows: the backend refuses to merge these
  // and install/update returns a conflict. Since list is read-only, detect
  // the same state from the returned DTOs and show a visible conflict.
  const officialIdentities = remotes
    .map((r) => officialKitIdentity(r.url))
    .filter((i): i is "canonical" | "legacy" => i !== null);
  const dualOfficialConflict =
    officialIdentities.includes("canonical") &&
    officialIdentities.includes("legacy");

  const isAgents = mode === "agents";

  return (
    <div className="flex flex-col gap-4" data-testid={`git-remotes-${mode}`}>
      {/* Add repository from Git remote */}
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="flex flex-col gap-3">
            <div>
              <div className="text-ui-base font-medium text-foreground">
                {isAgents ? "Agents from Git remotes" : "Skills from Git remotes"}
              </div>
              <div className="mt-1 text-ui-base leading-6 text-foreground-subtle">
                {isAgents ? (
                  <>
                    Install and update agent definitions from any Git
                    repository. Agents are synced into{" "}
                    <span className="font-mono text-foreground">
                      ~/.agents/agents/
                    </span>{" "}
                    (and bundled skills into{" "}
                    <span className="font-mono text-foreground">
                      ~/.agents/skills/
                    </span>
                    ).
                  </>
                ) : (
                  <>
                    Install and update skill packs from any Git repository.
                    Skills are synced into{" "}
                    <span className="font-mono text-foreground">
                      ~/.agents/skills/
                    </span>{" "}
                    (and bundled agents into{" "}
                    <span className="font-mono text-foreground">
                      ~/.agents/agents/
                    </span>
                    ).
                  </>
                )}
              </div>
            </div>

            <form
              onSubmit={handleSubmit}
              className="flex flex-wrap items-center gap-2"
            >
              <Input
                value={url}
                onChange={(e) => setUrl(e.currentTarget.value)}
                placeholder="owner/repo or https://github.com/owner/repo.git"
                aria-label="Git remote URL"
                className="min-w-[220px] flex-1"
              />
              <Input
                value={branch}
                onChange={(e) => setBranch(e.currentTarget.value)}
                placeholder="Branch (optional)"
                aria-label="Branch"
                className="w-40"
              />
              <Button type="submit" disabled={installing || url.trim() === ""}>
                <PlusIcon className="size-4" aria-hidden="true" />
                {installing ? "Installing…" : "Install"}
              </Button>
            </form>

            {dualOfficialConflict && (
              <div
                role="alert"
                data-testid="dual-official-kit-conflict"
                className="rounded-lg border border-destructive bg-panel px-3 py-2 text-ui-sm text-destructive"
              >
                Both the legacy official kit (archimedes-codes/skills) and the
                canonical official kit (archimedes-codes/workflows) are
                installed as separate remotes. Remove one of them before
                installing or updating the official kit — Archimedes does not
                merge them automatically.
              </div>
            )}

            {!hasOfficialKit && !listFailed && (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-card-border bg-panel px-3 py-2">
                <div className="flex items-center gap-2 text-ui-sm text-foreground-subtle">
                  <SparklesIcon
                    className="size-3.5 shrink-0 text-primary"
                    aria-hidden="true"
                  />
                  <span>
                    Quick install the official starter kit (
                    <span className="font-mono text-foreground">
                      {OFFICIAL_KIT_NAME}
                    </span>
                    )
                  </span>
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={installing}
                  onClick={() => void installFrom(OFFICIAL_KIT_URL)}
                >
                  Install starter kit
                </Button>
              </div>
            )}

            {error && <IpcErrorLine error={error} />}
            {notice && !error && (
              <div role="status" className="text-ui-sm text-foreground-subtle">
                {notice}
              </div>
            )}
          </div>
        </SettingsDataRow>
      </SettingsGroupCard>

      {/* Installed Git remotes */}
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="text-ui-base font-medium text-foreground">
                Installed remotes
              </div>
              <MutedCaption as="p" className="mt-0.5">
                {listFailed
                  ? "Could not load Git remotes."
                  : remotes.length === 0
                    ? "No Git remotes installed yet."
                    : `${remotes.length} ${remotes.length === 1 ? "remote" : "remotes"} tracked`}
              </MutedCaption>
            </div>
            {remotes.length > 1 && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={updatingAll}
                onClick={() => void handleUpdateAll()}
              >
                <RefreshCwIcon
                  className={cn("size-3.5", updatingAll && "animate-spin")}
                  aria-hidden="true"
                />
                {updatingAll ? "Updating all…" : "Update all"}
              </Button>
            )}
          </div>
        </SettingsDataRow>

        {loading ? (
          <SettingsDataRow>
            <div className="text-ui-sm text-foreground-subtle">
              Loading remotes…
            </div>
          </SettingsDataRow>
        ) : (
          remotes.map((remote) => {
            const isUpdating = Boolean(updatingIds[remote.id]);
            const updatedLabel = formatUpdatedAt(remote.updatedAt);
            const agentPills = remote.installedAgents.map((file) => ({
              key: `agent:${file}`,
              label: `@${agentDisplayName(file)}`,
            }));
            const skillPills = remote.installedSkills.map((skill) => ({
              key: `skill:${skill}`,
              label: `$${skill}`,
            }));
            const workflowPills = remote.installedWorkflows.map((slug) => ({
              key: `workflow:${slug}`,
              label: slug,
            }));
            const pills = isAgents
              ? [...agentPills, ...skillPills, ...workflowPills]
              : [...skillPills, ...agentPills, ...workflowPills];

            return (
              <SettingsDataRow key={remote.id}>
                <div
                  className="flex flex-col gap-2"
                  data-testid={`skill-remote-${remote.id}`}
                >
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="min-w-0 flex-1 space-y-1">
                      <div className="flex flex-wrap items-center gap-2">
                        {isHttpUrl(remote.url) ? (
                          <a
                            href={remote.url}
                            onClick={(e) => {
                              e.preventDefault();
                              void externalOpen(remote.url);
                            }}
                            className="inline-flex items-center gap-1 font-medium text-ui-base text-foreground hover:underline"
                          >
                            {remote.name}
                            <ExternalLinkIcon
                              className="size-3 text-foreground-subtle"
                              aria-hidden="true"
                            />
                          </a>
                        ) : (
                          <span className="font-medium text-ui-base text-foreground">
                            {remote.name}
                          </span>
                        )}
                        <SettingsBadge>{formatSummary(remote)}</SettingsBadge>
                        {remote.branch && (
                          <span className="inline-flex items-center gap-1 rounded bg-panel px-1.5 py-0.5 font-mono text-ui-xs text-foreground-subtle">
                            <GitBranchIcon
                              className="size-3"
                              aria-hidden="true"
                            />
                            {remote.branch}
                          </span>
                        )}
                        {remote.commit && (
                          <span className="inline-flex items-center gap-1 rounded bg-panel px-1.5 py-0.5 font-mono text-ui-xs text-foreground-subtle">
                            <GitCommitHorizontalIcon
                              className="size-3"
                              aria-hidden="true"
                            />
                            {remote.commit}
                          </span>
                        )}
                      </div>
                      <MutedCaption as="div" className="truncate font-mono">
                        {remote.url}
                        {updatedLabel ? ` · Updated ${updatedLabel}` : ""}
                      </MutedCaption>
                    </div>

                    <div className="flex shrink-0 items-center gap-1.5">
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        disabled={isUpdating || updatingAll}
                        aria-label={`Update ${remote.name}`}
                        onClick={() => void handleUpdateOne(remote)}
                      >
                        <RefreshCwIcon
                          className={cn(
                            "size-3.5",
                            isUpdating && "animate-spin",
                          )}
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
                            disabled={removingId === remote.id}
                            aria-label={`Remove ${remote.name}`}
                          >
                            <TrashIcon
                              className="size-3.5"
                              aria-hidden="true"
                            />
                          </Button>
                        </AlertDialogTrigger>
                        <AlertDialogContent>
                          <AlertDialogHeader>
                            <AlertDialogTitle>
                              Remove {remote.name}?
                            </AlertDialogTitle>
                            <AlertDialogDescription>
                              This removes the cloned remote and deletes the{" "}
                              {formatSummary(remote)} it installed from
                              ~/.agents/ (unless another remote provides them).
                            </AlertDialogDescription>
                          </AlertDialogHeader>
                          <AlertDialogFooter>
                            <AlertDialogCancel>Cancel</AlertDialogCancel>
                            <AlertDialogAction
                              onClick={() => void handleRemove(remote)}
                            >
                              Remove
                            </AlertDialogAction>
                          </AlertDialogFooter>
                        </AlertDialogContent>
                      </AlertDialog>
                    </div>
                  </div>

                  {pills.length > 0 && (
                    <div className="flex flex-wrap gap-1.5 pt-0.5">
                      {pills.map((pill) => (
                        <span
                          key={pill.key}
                          className="rounded-md border border-card-border bg-panel px-2 py-0.5 font-mono text-ui-xs text-foreground-subtle"
                        >
                          {pill.label}
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              </SettingsDataRow>
            );
          })
        )}
      </SettingsGroupCard>
    </div>
  );
}
