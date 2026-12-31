import { useState } from "react";
import type { ReactElement } from "react";
import { ArrowRightIcon, PencilIcon, PlusIcon, TrashIcon } from "lucide-react";
import type {
  AccessDirection,
  AccessPolicy,
  AccessRule,
  AppSettings,
  ChatFilePolicy,
  FilePolicy,
} from "@/lib/tauri";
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
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/components/lib/utils";
import {
  SettingsBadge,
  SettingsDataRow,
  SettingsGroupCard,
  SettingsRow,
} from "./primitives";
import { Field } from "./controls";
import { PolicyRow } from "./PolicyRow";
import {
  SettingsPageHeader,
  SettingsSectionGroup,
  SettingsStatusIndicator,
} from "./SettingsLayout";
import { SECTION_HEADERS, type SettingsSection } from "./settingsSections";

interface PermissionsSectionProps {
  settings: AppSettings | null;
  dialog: RuleDraft | null;
  setDialog: (draft: RuleDraft | null) => void;
  shellSandboxAvailable: boolean;
  shellSandboxSupported: boolean;
  onSave: (patch: Partial<AppSettings>) => void;
  onSaveRule: (rule: AccessRule, replaces?: AccessRule) => void;
  onRemoveRule: (rule: AccessRule) => void;
  onNavigate?: (section: SettingsSection) => void;
}

export interface RuleDraft {
  path: string;
  direction: AccessDirection;
  decision: "allow" | "deny";
  original?: AccessRule;
}

function ruleToDraft(rule: AccessRule): RuleDraft {
  return {
    path: rule.path,
    direction: rule.direction,
    decision: rule.decision,
    original: rule,
  };
}

function draftToRule(d: RuleDraft): AccessRule {
  return { path: d.path.trim(), direction: d.direction, decision: d.decision };
}

function RuleRow({
  rule,
  onEdit,
  onRemove,
}: {
  rule: AccessRule;
  onEdit: () => void;
  onRemove: () => void;
}): ReactElement {
  return (
    <SettingsDataRow>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="truncate font-mono text-ui-sm font-medium text-foreground">
              {rule.path}
            </span>
            <SettingsBadge>{rule.direction}</SettingsBadge>
          </div>
          <div
            className={cn(
              "mt-0.5 text-ui-xs font-medium",
              rule.decision === "deny"
                ? "text-warning"
                : "text-foreground-subtle",
            )}
          >
            {rule.decision}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={`Edit rule ${rule.path}`}
            onClick={onEdit}
          >
            <PencilIcon className="size-3.5" />
          </Button>
          <AlertDialog>
            <AlertDialogTrigger asChild>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                aria-label={`Remove rule ${rule.path}`}
              >
                <TrashIcon className="size-3.5" />
              </Button>
            </AlertDialogTrigger>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>Remove rule {rule.path}?</AlertDialogTitle>
                <AlertDialogDescription>
                  The rule stops applying, and the posture selects above decide
                  again.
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
    </SettingsDataRow>
  );
}

function PermissionsDialog({
  initial,
  onSave,
  onClose,
}: {
  initial: RuleDraft;
  onSave: (rule: AccessRule, replaces?: AccessRule) => void;
  onClose: () => void;
}): ReactElement {
  const [draft, setDraft] = useState(initial);
  const set = (patch: Partial<RuleDraft>) =>
    setDraft((d) => ({ ...d, ...patch }));
  const valid = draft.path.trim() !== "";
  return (
    <Dialog open onOpenChange={(nextOpen) => !nextOpen && onClose()}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>
            {initial.path === "" ? "Add rule" : `Edit rule ${initial.path}`}
          </DialogTitle>
          <DialogDescription>
            Stored in settings.json. Deny beats allow on the same path; the more
            specific path wins. Rules never apply to bash.
          </DialogDescription>
        </DialogHeader>
        <div className="grid gap-3">
          <Field label="Path">
            <Input
              value={draft.path}
              placeholder="~/.pi/agent"
              aria-label="Path"
              onChange={(e) => set({ path: e.currentTarget.value })}
            />
          </Field>
          <Field label="Direction">
            <Select
              value={draft.direction}
              onValueChange={(v) => set({ direction: v as AccessDirection })}
            >
              <SelectTrigger aria-label="Direction" className="w-56">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="read">Read</SelectItem>
                <SelectItem value="write">Write</SelectItem>
                <SelectItem value="readWrite">Read &amp; write</SelectItem>
              </SelectContent>
            </Select>
          </Field>
          <Field label="Decision">
            <Select
              value={draft.decision}
              onValueChange={(v) =>
                set({ decision: v as RuleDraft["decision"] })
              }
            >
              <SelectTrigger aria-label="Decision" className="w-56">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="allow">allow</SelectItem>
                <SelectItem value="deny">deny</SelectItem>
              </SelectContent>
            </Select>
          </Field>
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button
            disabled={!valid}
            onClick={() => onSave(draftToRule(draft), draft.original)}
          >
            Save
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/**
 * Settings → Permissions: makes Coding Spaces vs Chat policies explicit on one
 * screen while preserving every ADR 0030 safety disclosure (open default,
 * protected-dir guard-rail carve-out, bash scope boundary, and Landlock status).
 */
export default function PermissionsSection({
  settings,
  dialog,
  setDialog,
  shellSandboxAvailable,
  shellSandboxSupported,
  onSave,
  onSaveRule,
  onRemoveRule,
  onNavigate,
}: PermissionsSectionProps): ReactElement | null {
  if (settings === null) return null;

  const policy = (direction: "reads" | "writes" | "shell"): AccessPolicy =>
    settings.filePolicy?.[direction] ?? "allow";

  const savePolicy = (
    direction: "reads" | "writes" | "shell",
    value: AccessPolicy,
  ): void => {
    const fp = settings.filePolicy;
    const current: FilePolicy = {
      ...fp,
      reads: policy("reads"),
      writes: policy("writes"),
      shell: policy("shell"),
    };
    onSave({ filePolicy: { ...current, [direction]: value } });
  };

  const updateChatPolicy = (patch: Partial<ChatFilePolicy>) => {
    if (!settings.chat) return;
    onSave({
      chat: {
        ...settings.chat,
        filePolicy: { ...settings.chat.filePolicy, ...patch },
      },
    });
  };

  const rules = settings.filePolicy?.rules ?? [];

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.permissions.title}
        subtitle={SECTION_HEADERS.permissions.subtitle}
        actions={
          <Button
            type="button"
            onClick={() =>
              setDialog({ path: "", direction: "read", decision: "deny" })
            }
          >
            <PlusIcon className="size-4" aria-hidden="true" />
            Add rule
          </Button>
        }
      />

      {/* Coding Spaces policy */}
      <SettingsSectionGroup
        title="Coding Spaces policy"
        description="Applies to agent file and shell tools inside coding Spaces."
      >
        <SettingsGroupCard>
          <PolicyRow
            label="Reads"
            settingId="permissions.spacesReads"
            description={
              <>
                Reading files outside the boundary (the Space folder and
                skill/agent directories). "Don't ask me" = no prompt and no log;
                "Ask me" prompts; "Sandboxed" refuses.
              </>
            }
            value={policy("reads")}
            onChange={(value) => savePolicy("reads", value)}
          />
          <PolicyRow
            label="Writes"
            settingId="permissions.spacesWrites"
            description={
              <>
                Writing files outside the boundary. "Don't ask me" lets the
                agent write anywhere with no prompt. The protected
                agent-definition directories (global skills and agents) are a
                guard-rail — not a security boundary — and a matching rule can
                turn that refusal into a prompt; shell and sudo_exec reach them
                by design, and the guard-rail follows the protected list rather
                than the folder.
              </>
            }
            value={policy("writes")}
            onChange={(value) => savePolicy("writes", value)}
          />
          <PolicyRow
            label="Shell"
            settingId="permissions.spacesShell"
            description={
              <>
                The bash tool (sudo_exec and MCP tools have their own gates).
                "Don't ask me" runs commands anywhere with no prompt.
                {shellSandboxAvailable && shellSandboxSupported
                  ? " Sandboxed confines writes to your Space and temp dirs (/tmp, /var/tmp) via Landlock with no network rules."
                  : null}
                {shellSandboxAvailable && !shellSandboxSupported ? (
                  <>
                    {" "}
                    "Sandboxed" cannot run on this machine: this kernel has no
                    Landlock, so sandboxed commands will fail instead of running
                    unsandboxed.
                  </>
                ) : null}
              </>
            }
            value={policy("shell")}
            onChange={(value) => savePolicy("shell", value)}
            hideSandbox={!shellSandboxAvailable}
            sandboxDisabled={!shellSandboxSupported}
          />
          <SettingsRow
            label={
              <span className="flex flex-wrap items-center gap-2">
                <span>Trust new Spaces by default</span>
                {settings.defaultTrustNewSpaces ? (
                  <SettingsStatusIndicator tone="warning">
                    Auto-trusted
                  </SettingsStatusIndicator>
                ) : null}
              </span>
            }
            description="New Spaces start trusted (skip permission prompts). A trusted Space's agent can also write its own instruction directories without asking — deny those paths with a rule below if you want that to still prompt."
            control={
              <Switch
                checked={settings.defaultTrustNewSpaces}
                aria-label="Trust new Spaces by default"
                onCheckedChange={(checked) =>
                  onSave({ defaultTrustNewSpaces: checked })
                }
              />
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>

      {/* Path rules for Spaces */}
      <SettingsSectionGroup
        title="File access rules (Spaces)"
        description="Per-path allow and deny overrides for file tools."
      >
        <SettingsGroupCard>
          <SettingsRow
            label="Rules apply to the file tools only"
            settingId="permissions.rules"
            description={
              <>
                These rules apply to the file tools (`read`, `write`, `edit`,
                `grep`, `glob`).{" "}
                <b>
                  bash runs with your own user's OS permissions — it is not
                  covered here.
                </b>{" "}
                To stop the agent reaching something with <code>bash</code>,
                remove your user's access to it.
              </>
            }
            control={null}
          />
          {rules.length === 0 ? (
            <SettingsDataRow className="px-5 py-4">
              <div className="space-y-3 text-ui-sm text-foreground-subtle">
                <div>No rules yet.</div>
                <div>
                  Three starter rules exist for a clean install:{" "}
                  <code>~</code> read/write <em>allow</em> and <code>/</code>{" "}
                  read <em>allow</em> (both document the open default), and{" "}
                  <code>~/.pi/agent</code> read <em>deny</em> (covers{" "}
                  <code>~/.pi/agent/auth.json</code>; a default you can delete).
                </div>
                <div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() =>
                      setDialog({
                        path: "~/.pi/agent",
                        direction: "read",
                        decision: "deny",
                      })
                    }
                  >
                    Add default rule
                  </Button>
                </div>
              </div>
            </SettingsDataRow>
          ) : (
            rules.map((rule) => (
              <RuleRow
                key={`${rule.path}|${rule.direction}|${rule.decision}`}
                rule={rule}
                onEdit={() => setDialog(ruleToDraft(rule))}
                onRemove={() => onRemoveRule(rule)}
              />
            ))
          )}
        </SettingsGroupCard>
      </SettingsSectionGroup>

      {/* Dedicated Chat policy — explicit comparison beside Spaces */}
      {settings.chat ? (
        <SettingsSectionGroup
          title="Chat policy"
          description="Separate policy for Chat mode (applies when file editing or shell commands are enabled in Chat)."
          action={
            onNavigate ? (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={() => onNavigate("chat")}
                className="h-7 gap-1 px-2 text-ui-xs text-foreground-subtle hover:text-foreground"
              >
                Chat capabilities
                <ArrowRightIcon className="size-3" aria-hidden="true" />
              </Button>
            ) : undefined
          }
        >
          <div data-testid="permissions-chat-policy-card">
            <SettingsGroupCard>
              <PolicyRow
                label="Reads"
                ariaLabel="Chat reads"
                settingId="permissions.chatPolicy"
                description="File reads outside Chat's workspace."
                value={settings.chat.filePolicy.reads}
                onChange={(reads) => updateChatPolicy({ reads })}
              />
              <PolicyRow
                label="Writes"
                ariaLabel="Chat writes"
                description={
                  settings.chat.allowFileEdits
                    ? "File edits outside Chat's workspace."
                    : "File edits outside Chat's workspace (currently off in Chat capabilities)."
                }
                value={settings.chat.filePolicy.writes}
                onChange={(writes) => updateChatPolicy({ writes })}
              />
              <PolicyRow
                label="Shell"
                ariaLabel="Chat shell"
                description={
                  settings.chat.allowShell
                    ? "Shell commands run in Chat."
                    : "Shell commands run in Chat (currently off in Chat capabilities)."
                }
                value={settings.chat.filePolicy.shell}
                onChange={(shell) => updateChatPolicy({ shell })}
                hideSandbox={!shellSandboxAvailable}
                sandboxDisabled={!shellSandboxSupported}
              />
            </SettingsGroupCard>
          </div>
        </SettingsSectionGroup>
      ) : null}

      {dialog !== null && (
        <PermissionsDialog
          initial={dialog}
          onSave={onSaveRule}
          onClose={() => setDialog(null)}
        />
      )}
    </div>
  );
}
