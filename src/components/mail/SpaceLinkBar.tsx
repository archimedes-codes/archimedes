import { useEffect, useState, type FormEvent } from "react";
import {
  BookmarkPlus,
  Check,
  FolderGit2,
  FolderPlus,
  FolderSearch,
  ListTodo,
  TerminalSquare,
  X,
} from "lucide-react";
import { basenameOfPath } from "../../lib/paths";
import type { TaskRow } from "../../lib/tauri";
import { useAppMode } from "../../store/appMode";
import { useMail } from "../../store/mail";
import { useMailAi } from "../../store/mailAi";
import { useMailLinks } from "../../store/mailLinks";
import { useSessions } from "../../store/sessions";
import { cn } from "../lib/utils";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../ui/select";

/** Compact inline Space-linking controls (`Link Space` selector + `Check Spaces`),
 *  mounted on the right of the MailReadingPane toolbar so unlinked threads take
 *  zero extra header rows. */
export function SpaceLinkActions() {
  const activeThread = useMail((s) => s.activeThread);
  const threadId = activeThread?.summary.id ?? null;
  const storeLinks = useMailLinks((s) =>
    threadId ? s.linksByThread[threadId] : undefined,
  );
  const linksLoading = useMailLinks((s) => s.loading);
  const spaces = useSessions((s) => s.spaces);

  if (!activeThread) return null;

  const { summary } = activeThread;
  const accountId = summary.accountId;
  const currentThreadId = summary.id;
  const rawLinks = storeLinks ?? summary.spaceLinks;
  const visibleLinks = rawLinks.filter((link) => link.state !== "dismissed");
  const linkedSpacePaths = new Set(visibleLinks.map((l) => l.spacePath));
  const linkableSpaces = spaces.filter((s) => !linkedSpacePaths.has(s.path));

  const handleCheckSpaces = () => {
    useAppMode.getState().setMailSidecarOpen(true);
    const prompt = [
      `Check which Space relates to email conversation "${summary.subject || "(no subject)"}" (thread ${currentThreadId}).`,
      `Use list_spaces_context to inspect available Spaces, and if a Space matches, call link_mail_to_space for account ${accountId} and thread ${currentThreadId}.`,
    ].join(" ");
    void useMailAi.getState().sendMailPrompt(prompt, {
      accountId,
      threadId: currentThreadId,
    });
  };

  return (
    <div className="ml-auto flex shrink-0 items-center gap-1">
      {linkableSpaces.length > 0 ? (
        <Select
          value=""
          disabled={linksLoading}
          onValueChange={(nextPath) => {
            if (!nextPath) return;
            void useMailLinks
              .getState()
              .linkThreadToSpace(accountId, currentThreadId, nextPath, false);
          }}
        >
          <SelectTrigger
            variant="ghost"
            size="sm"
            aria-label="Link Space"
            className="h-7 px-2 text-ui-xs text-foreground-subtle hover:text-foreground"
          >
            <FolderPlus className="size-3.5 shrink-0" />
            <SelectValue placeholder="Link Space" />
          </SelectTrigger>
          <SelectContent position="popper" align="end">
            {linkableSpaces.map((space) => (
              <SelectItem key={space.path} value={space.path}>
                {basenameOfPath(space.path) || space.path}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      ) : null}
      <Button
        type="button"
        variant="ghost"
        size="sm"
        onClick={handleCheckSpaces}
        className="shrink-0 text-ui-xs text-foreground-subtle hover:text-foreground"
      >
        <FolderSearch className="size-3.5" />
        Check Spaces
      </Button>
    </div>
  );
}

export interface SpaceLinkBarProps {
  /** Hide the inline `Link Space` / `Check Spaces` controls when mounted
   *  elsewhere (e.g. inline in the MailReadingPane action toolbar). */
  hideInlineActions?: boolean;
}

export default function SpaceLinkBar({
  hideInlineActions = false,
}: SpaceLinkBarProps = {}) {
  const activeThread = useMail((s) => s.activeThread);
  const threadId = activeThread?.summary.id ?? null;

  const storeLinks = useMailLinks((s) =>
    threadId ? s.linksByThread[threadId] : undefined,
  );
  const linksLoading = useMailLinks((s) => s.loading);
  const linksError = useMailLinks((s) => s.error);
  const rules = useMailLinks((s) => s.rules);
  const spaces = useSessions((s) => s.spaces);

  const [creatingForLinkId, setCreatingForLinkId] = useState<string | null>(
    null,
  );
  const [taskTitle, setTaskTitle] = useState("");
  const [taskBody, setTaskBody] = useState("");
  const [createdTasksByLink, setCreatedTasksByLink] = useState<
    Record<string, TaskRow>
  >({});

  useEffect(() => {
    setCreatingForLinkId(null);
    setTaskTitle("");
    setTaskBody("");
    setCreatedTasksByLink({});
  }, [threadId]);

  if (!activeThread) return null;

  const { summary, messages } = activeThread;
  const accountId = summary.accountId;
  const currentThreadId = summary.id;
  const rawLinks = storeLinks ?? summary.spaceLinks;
  const visibleLinks = rawLinks.filter((link) => link.state !== "dismissed");
  const senderEmail =
    messages[messages.length - 1]?.from[0]?.email?.trim().toLowerCase() ??
    summary.participants[0]?.email?.trim().toLowerCase() ??
    null;

  if (hideInlineActions && visibleLinks.length === 0 && !linksError) {
    return null;
  }

  const handleOpenCreateTask = (linkId: string) => {
    if (creatingForLinkId === linkId) {
      setCreatingForLinkId(null);
      return;
    }
    setCreatingForLinkId(linkId);
    setTaskTitle(summary.subject || "");
    setTaskBody(summary.snippet || "");
  };

  const handleCreateTaskSubmit = (
    event: FormEvent<HTMLFormElement>,
    linkId: string,
    spacePath: string,
  ) => {
    event.preventDefault();
    const trimmedTitle = taskTitle.trim();
    if (!trimmedTitle) return;
    const trimmedBody = taskBody.trim();
    void useMailLinks
      .getState()
      .createTaskInSpace(
        accountId,
        currentThreadId,
        spacePath,
        trimmedTitle,
        trimmedBody || null,
      )
      .then((created) => {
        if (created) {
          setCreatedTasksByLink((prev) => ({ ...prev, [linkId]: created }));
          setCreatingForLinkId(null);
        }
      });
  };

  return (
    <div
      data-testid="space-link-bar"
      className="flex shrink-0 flex-col border-b border-border bg-surface/30"
    >
      <div className="flex flex-wrap items-center gap-2 px-3 py-1">
        {visibleLinks.length > 0 ? (
          <div className="flex min-w-0 flex-1 flex-col gap-1.5">
            {visibleLinks.map((link) => {
              const spaceName =
                basenameOfPath(link.spacePath) || link.spacePath;
              const isSuggested = link.state === "suggested";
              const spacePaths = Array.from(
                new Set([link.spacePath, ...spaces.map((s) => s.path)]),
              );
              const createdTask = createdTasksByLink[link.id];

              return (
                <div
                  key={link.id}
                  data-testid={`space-link-item-${link.id}`}
                  className="flex flex-col gap-1.5"
                >
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span
                      title={link.reason}
                      className={cn(
                        "inline-flex items-center gap-1 rounded-md border border-border px-2 py-0.5 text-ui-xs",
                        isSuggested
                          ? "bg-surface text-foreground-subtle"
                          : "bg-selected font-medium text-foreground",
                      )}
                    >
                      <FolderGit2 className="size-3 shrink-0" />
                      <span>{spaceName}</span>
                      <span className="rounded bg-card px-1 py-0.5 text-ui-xs text-foreground-subtle">
                        {isSuggested ? "Suggested" : "Linked"}
                      </span>
                    </span>

                    {isSuggested ? (
                      <>
                        <Button
                          type="button"
                          variant="outline"
                          size="xs"
                          disabled={linksLoading}
                          onClick={() =>
                            void useMailLinks
                              .getState()
                              .setLinkState(
                                accountId,
                                currentThreadId,
                                link.id,
                                "confirmed",
                              )
                          }
                        >
                          <Check className="size-3" />
                          Confirm
                        </Button>
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          disabled={linksLoading}
                          onClick={() =>
                            void useMailLinks
                              .getState()
                              .setLinkState(
                                accountId,
                                currentThreadId,
                                link.id,
                                "dismissed",
                              )
                          }
                        >
                          <X className="size-3" />
                          Dismiss
                        </Button>
                      </>
                    ) : (
                      <>
                        {senderEmail ? (
                          rules.some(
                            (r) =>
                              r.spacePath === link.spacePath &&
                              r.patternType.toLowerCase() === "sender_email" &&
                              r.pattern.trim().toLowerCase() === senderEmail,
                          ) ? (
                            <span className="rounded bg-surface px-1.5 py-0.5 text-ui-xs text-foreground-subtle">
                              Remembered
                            </span>
                          ) : (
                            <Button
                              type="button"
                              variant="ghost"
                              size="xs"
                              disabled={linksLoading}
                              title={`Always link emails from ${senderEmail} to ${spaceName}`}
                              onClick={() =>
                                void useMailLinks
                                  .getState()
                                  .saveRule(
                                    link.spacePath,
                                    "sender_email",
                                    senderEmail,
                                  )
                              }
                            >
                              <BookmarkPlus className="size-3" />
                              Always link sender
                            </Button>
                          )
                        ) : null}
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          disabled={linksLoading}
                          aria-label={`Unlink ${spaceName}`}
                          title={`Unlink ${spaceName}`}
                          onClick={() =>
                            void useMailLinks
                              .getState()
                              .setLinkState(
                                accountId,
                                currentThreadId,
                                link.id,
                                "dismissed",
                              )
                          }
                        >
                          <X className="size-3" />
                          Unlink
                        </Button>
                      </>
                    )}

                    {spacePaths.length > 0 ? (
                      <Select
                        value={link.spacePath}
                        disabled={linksLoading}
                        onValueChange={(nextPath) => {
                          if (nextPath && nextPath !== link.spacePath) {
                            void useMailLinks
                              .getState()
                              .setLinkState(
                                accountId,
                                currentThreadId,
                                link.id,
                                "confirmed",
                                nextPath,
                              );
                          }
                        }}
                      >
                        <SelectTrigger
                          variant="ghost"
                          size="sm"
                          aria-label={`Change Space for ${spaceName}`}
                          className="text-ui-xs"
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent position="popper" align="start">
                          {spacePaths.map((path) => (
                            <SelectItem key={path} value={path}>
                              {basenameOfPath(path) || path}
                            </SelectItem>
                          ))}
                        </SelectContent>
                      </Select>
                    ) : null}

                    <Button
                      type="button"
                      variant="secondary"
                      size="xs"
                      disabled={linksLoading}
                      onClick={() =>
                        void useMailLinks
                          .getState()
                          .openSpaceSession(
                            accountId,
                            currentThreadId,
                            link.spacePath,
                          )
                      }
                    >
                      <TerminalSquare className="size-3" />
                      Open Session in {spaceName}
                    </Button>

                    <Button
                      type="button"
                      variant="outline"
                      size="xs"
                      disabled={linksLoading}
                      onClick={() => handleOpenCreateTask(link.id)}
                    >
                      <ListTodo className="size-3" />
                      Create Task in {spaceName}
                    </Button>

                    {createdTask ? (
                      <span
                        data-testid={`created-task-badge-${link.id}`}
                        className="inline-flex items-center rounded border border-border bg-selected px-1.5 py-0.5 text-ui-xs font-medium text-foreground"
                      >
                        Created #{createdTask.number}
                      </span>
                    ) : null}
                  </div>

                  {creatingForLinkId === link.id ? (
                    <form
                      onSubmit={(e) =>
                        handleCreateTaskSubmit(e, link.id, link.spacePath)
                      }
                      className="flex flex-col gap-1.5 rounded-md border border-border bg-card p-2"
                    >
                      <Input
                        size="sm"
                        aria-label="Task title"
                        placeholder="Task title"
                        value={taskTitle}
                        onChange={(e) => setTaskTitle(e.target.value)}
                      />
                      <textarea
                        aria-label="Task body"
                        placeholder="Optional description"
                        rows={2}
                        value={taskBody}
                        onChange={(e) => setTaskBody(e.target.value)}
                        className="w-full rounded-md border border-input-border bg-input px-2 py-1 text-ui-xs text-foreground outline-none focus:border-brand"
                      />
                      <div className="flex items-center justify-end gap-1.5">
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          onClick={() => setCreatingForLinkId(null)}
                        >
                          Cancel
                        </Button>
                        <Button
                          type="submit"
                          size="xs"
                          disabled={linksLoading || taskTitle.trim().length === 0}
                        >
                          Create task
                        </Button>
                      </div>
                    </form>
                  ) : null}
                </div>
              );
            })}
          </div>
        ) : null}

        {!hideInlineActions ? <SpaceLinkActions /> : null}
      </div>

      {linksError ? (
        <div
          role="alert"
          className="flex items-center justify-between gap-2 border-t border-border bg-destructive/10 px-3 py-1 text-ui-xs text-destructive"
        >
          <span className="min-w-0 flex-1 truncate">{linksError}</span>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Dismiss Space link error"
            onClick={() => useMailLinks.getState().clearError()}
          >
            <X className="size-3" />
          </Button>
        </div>
      ) : null}
    </div>
  );
}
