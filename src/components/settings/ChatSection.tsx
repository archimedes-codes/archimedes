import type { ReactElement } from "react";
import { ArrowRightIcon } from "lucide-react";
import type {
  AppSettings,
  ChatFilePolicy,
  ChatSettings,
  ModelDto,
} from "@/lib/tauri";
import ModelPicker from "@/components/ModelPicker";
import { modelItemsFromCatalog } from "@/components/ModelPickerDialog";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import ChatMemoriesCard from "./ChatMemoriesCard";
import { PolicyRow } from "./PolicyRow";
import { SettingsGroupCard, SettingsRow } from "./primitives";
import { SettingsPageHeader, SettingsSectionGroup } from "./SettingsLayout";
import { SECTION_HEADERS, type SettingsSection } from "./settingsSections";

export interface ChatSectionProps {
  settings: AppSettings | null;
  models: ModelDto[];
  thinkingLevelUnion: string[];
  shellSandboxAvailable: boolean;
  shellSandboxSupported: boolean;
  onSave: (patch: Partial<AppSettings>) => void;
  onNavigate?: (section: SettingsSection) => void;
}

/**
 * Settings → Chat: per-mode model/thinking defaults, opt-in capabilities,
 * Chat memory, dedicated Chat file & shell policy, and the memories panel.
 */
export default function ChatSection({
  settings,
  models,
  thinkingLevelUnion,
  shellSandboxAvailable,
  shellSandboxSupported,
  onSave,
  onNavigate,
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
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.chat.title}
        subtitle={SECTION_HEADERS.chat.subtitle}
      />

      <SettingsSectionGroup title="Model defaults">
        <div data-testid="chat-model-defaults-card">
          <SettingsGroupCard>
            <SettingsRow
              label="Default Chat model"
              description="Model for new Chat sessions (falls back to the app default when unset)."
              settingId="chat.defaultModel"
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
              description="Thinking depth for new Chat sessions (falls back to the model or app default when unset)."
              settingId="chat.defaultThinkingLevel"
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
      </SettingsSectionGroup>

      <SettingsSectionGroup
        title="Capabilities"
        description="Opt-in tools for Chat sessions. Changes apply to new or resumed chats."
      >
        <div data-testid="chat-capabilities-card">
          <SettingsGroupCard>
            <SettingsRow
              label="Allow file editing"
              description="Enable write and edit tools in Chat, governed by Chat's Writes policy."
              settingId="chat.allowFileEdits"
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
              description="Enable the bash tool in Chat, governed by Chat's Shell policy."
              settingId="chat.allowShell"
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
              description="Enable script execution via codemode in Chat sessions."
              settingId="chat.allowCodemode"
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
              description="Allow Chat sessions to delegate work to subagents."
              settingId="chat.allowSubagents"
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
              description="Expose configured MCP servers to Chat sessions."
              settingId="chat.allowMcp"
              control={
                <Switch
                  checked={chat.allowMcp}
                  aria-label="Allow MCP servers"
                  onCheckedChange={(checked) =>
                    updateChat({ allowMcp: checked })
                  }
                />
              }
            />
            <SettingsRow
              label="Chat memory"
              description="Inject saved memories into Chat sessions. Turning this off stops the digest being injected — Chat can still save memories via the remember tool, and nothing here deletes anything."
              settingId="chat.memoryEnabled"
              control={
                <Switch
                  checked={chat.memoryEnabled}
                  aria-label="Chat memory"
                  onCheckedChange={(checked) =>
                    updateChat({ memoryEnabled: checked })
                  }
                />
              }
            />
          </SettingsGroupCard>
        </div>
      </SettingsSectionGroup>

      <SettingsSectionGroup
        title="Chat permissions"
        description="Independent of Coding Spaces permissions."
        action={
          onNavigate ? (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => onNavigate("permissions")}
              className="h-7 gap-1 px-2 text-ui-xs text-foreground-subtle hover:text-foreground"
            >
              Compare in Permissions
              <ArrowRightIcon className="size-3" aria-hidden="true" />
            </Button>
          ) : undefined
        }
      >
        <div data-testid="chat-permissions-card">
          <SettingsGroupCard>
            <PolicyRow
              label="Reads"
              description="File reads outside Chat's workspace."
              value={chat.filePolicy.reads}
              onChange={(reads) => updatePolicy({ reads })}
            />
            <PolicyRow
              label="Writes"
              description="File edits outside Chat's workspace when file editing is enabled."
              value={chat.filePolicy.writes}
              onChange={(writes) => updatePolicy({ writes })}
            />
            <PolicyRow
              label="Shell"
              description={
                <>
                  Shell commands in Chat when shell commands are enabled.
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
      </SettingsSectionGroup>

      <SettingsSectionGroup title="Saved memories">
        <ChatMemoriesCard />
      </SettingsSectionGroup>
    </div>
  );
}
