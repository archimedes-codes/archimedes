import type { ReactElement } from "react";
import type {
  AppSettings,
  ChatFilePolicy,
  ChatSettings,
  ModelDto,
} from "@/lib/tauri";
import ModelPicker from "@/components/ModelPicker";
import { modelItemsFromCatalog } from "@/components/ModelPickerDialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { PolicyRow } from "./PolicyRow";
import { SettingsGroupCard, SettingsRow } from "./primitives";

export interface ChatSectionProps {
  settings: AppSettings | null;
  models: ModelDto[];
  thinkingLevelUnion: string[];
  /** Whether the Shell `Sandboxed` tier can be offered (Linux Landlock only). */
  shellSandboxAvailable: boolean;
  /** Whether this kernel can enforce Landlock for confined shell commands. */
  shellSandboxSupported: boolean;
  /** Immediate-save handler (`SettingsPage`'s `update`). */
  onSave: (patch: Partial<AppSettings>) => void;
}

/**
 * Settings → Chat: per-mode model/thinking defaults, opt-in capabilities
 * (file editing, shell, Code Mode, subagents, MCP), and dedicated Chat file &
 * shell permissions independent of coding Spaces.
 */
export default function ChatSection({
  settings,
  models,
  thinkingLevelUnion,
  shellSandboxAvailable,
  shellSandboxSupported,
  onSave,
}: ChatSectionProps): ReactElement | null {
  if (settings === null) return null;

  const chat = settings.chat;
  const storedThinking = chat.defaultThinkingLevel;
  const storedLevelOutsideUnion =
    storedThinking && !thinkingLevelUnion.includes(storedThinking)
      ? storedThinking
      : null;

  const updateChat = (patch: Partial<ChatSettings>) =>
    onSave({ chat: { ...chat, ...patch } });

  const updatePolicy = (patch: Partial<ChatFilePolicy>) =>
    updateChat({ filePolicy: { ...chat.filePolicy, ...patch } });

  return (
    <div className="space-y-3">
      {/* Card 1 — Model & thinking defaults for fresh Chat sessions. */}
      <div data-testid="chat-model-defaults-card">
        <SettingsGroupCard>
          <SettingsRow
            label="Default Chat model"
            description="The model new Chat sessions start with (falls back to the app default model when unset)."
            control={
              <ModelPicker
                label="Default Chat model"
                value={chat.defaultModel ?? ""}
                placeholder="App default"
                items={[
                  ...modelItemsFromCatalog(
                    models.map((model) => `${model.provider}/${model.id}`),
                    settings.providers,
                  ),
                  { value: "", name: "App default" },
                ]}
                onSelect={(value) =>
                  updateChat({ defaultModel: value === "" ? null : value })
                }
              />
            }
          />
          <SettingsRow
            label="Default Chat thinking level"
            description="The thinking level new Chat sessions start with (falls back to the model or app default when unset)."
            control={
              <Select
                value={chat.defaultThinkingLevel ?? ""}
                onValueChange={(value) =>
                  updateChat({
                    defaultThinkingLevel: value === "" ? null : value,
                  })
                }
              >
                <SelectTrigger
                  aria-label="Default Chat thinking level"
                  className="w-48"
                >
                  <SelectValue placeholder="App default" />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="">App default</SelectItem>
                  {thinkingLevelUnion.map((level) => (
                    <SelectItem key={level} value={level}>
                      {level}
                    </SelectItem>
                  ))}
                  {storedLevelOutsideUnion !== null && (
                    <SelectItem value={storedLevelOutsideUnion} disabled>
                      {storedLevelOutsideUnion}
                    </SelectItem>
                  )}
                </SelectContent>
              </Select>
            }
          />
        </SettingsGroupCard>
      </div>

      {/* Card 2 — Opt-in capabilities beyond Chat's default read-only/web/board/mail set. */}
      <div data-testid="chat-capabilities-card">
        <SettingsGroupCard>
          <SettingsRow
            label="Allow file editing"
            description="Enable the write and edit tools in Chat sessions. Governed by Chat's Writes permission below. Takes effect on new or resumed chats."
            control={
              <Switch
                checked={chat.allowFileEdits}
                aria-label="Allow file editing"
                onCheckedChange={(checked) =>
                  updateChat({ allowFileEdits: checked })
                }
              />
            }
          />
          <SettingsRow
            label="Allow shell commands"
            description="Enable the bash tool in Chat sessions to run shell commands. Governed by Chat's Shell permission below. Takes effect on new or resumed chats."
            control={
              <Switch
                checked={chat.allowShell}
                aria-label="Allow shell commands"
                onCheckedChange={(checked) =>
                  updateChat({ allowShell: checked })
                }
              />
            }
          />
          <SettingsRow
            label="Allow Code Mode"
            description="Enable script execution via codemode in Chat sessions. Takes effect on new or resumed chats."
            control={
              <Switch
                checked={chat.allowCodemode}
                aria-label="Allow Code Mode"
                onCheckedChange={(checked) =>
                  updateChat({ allowCodemode: checked })
                }
              />
            }
          />
          <SettingsRow
            label="Allow subagents"
            description="Allow Chat sessions to delegate work to subagents. Takes effect on new or resumed chats."
            control={
              <Switch
                checked={chat.allowSubagents}
                aria-label="Allow subagents"
                onCheckedChange={(checked) =>
                  updateChat({ allowSubagents: checked })
                }
              />
            }
          />
          <SettingsRow
            label="Allow MCP servers"
            description="Expose your configured MCP servers to Chat sessions. Takes effect on new or resumed chats."
            control={
              <Switch
                checked={chat.allowMcp}
                aria-label="Allow MCP servers"
                onCheckedChange={(checked) => updateChat({ allowMcp: checked })}
              />
            }
          />
        </SettingsGroupCard>
      </div>

      {/* Card 3 — Dedicated Chat file & shell access policy (independent of coding Spaces). */}
      <div data-testid="chat-permissions-card">
        <SettingsGroupCard>
          <PolicyRow
            label="Reads"
            description="File reads outside Chat's workspace. Sandboxed confines reads to Chat's workspace and skill/agent directories; Ask me prompts before reading elsewhere; Don't ask me allows reading anywhere."
            value={chat.filePolicy.reads}
            onChange={(reads) => updatePolicy({ reads })}
          />
          <PolicyRow
            label="Writes"
            description="File edits outside Chat's workspace (active when file editing is enabled). Sandboxed confines writes to Chat's workspace; Ask me prompts first; Don't ask me allows writing anywhere."
            value={chat.filePolicy.writes}
            onChange={(writes) => updatePolicy({ writes })}
          />
          <PolicyRow
            label="Shell"
            description={
              <>
                Shell commands run in Chat (active when shell commands are
                enabled). Ask me prompts before running; Don't ask me runs
                without asking.
                {shellSandboxAvailable && !shellSandboxSupported && (
                  <span className="mt-1 block text-foreground-subtlest">
                    Sandboxed is unavailable on this kernel (Landlock not
                    supported).
                  </span>
                )}
              </>
            }
            value={chat.filePolicy.shell}
            onChange={(shell) => updatePolicy({ shell })}
            hideSandbox={!shellSandboxAvailable}
            sandboxDisabled={!shellSandboxSupported}
          />
        </SettingsGroupCard>
      </div>
    </div>
  );
}
