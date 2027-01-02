import { useEffect, useMemo, useRef, useState } from "react";
import type { ReactElement } from "react";

import { getAppInfo } from "@/lib/version";
import {
  getProviderBudget,
  listKnownProviders,
  listModels,
  listProviderStatuses,
  listSessions,
  listTools,
  shellSandboxAvailable,
  type AccessRule,
  type KnownProvider,
  type McpServerEntry,
  type ModelDto,
  type ProviderBudgetRowDto,
  type ProviderConfig,
} from "@/lib/tauri";
import {
  buildAddProviderPatch,
  buildCommitProviderPatch,
  resolveThinkingLevelOptions,
  type AddProviderTemplate,
} from "@/lib/providerSettings";
import { MenuPanel } from "@/components/MenuPanel";
import { useSettingsDocument } from "@/hooks/useSettingsDocument";
import { useSessions } from "@/store/sessions";
import { useModelCatalog } from "@/store/modelCatalog";
import { useOnboarding } from "@/store/onboarding";
import { useAppMode } from "@/store/appMode";
import { useSettingsNavigation } from "@/store/settingsNavigation";
import GeneralSection from "./GeneralSection";
import AppearanceSection from "./AppearanceSection";
import NotificationsSection from "./NotificationsSection";
import StartupSection from "./StartupSection";
import ModesSection from "./ModesSection";
import SpacesSection from "./SpacesSection";
import ChatSection from "./ChatSection";
import ProviderSection from "./ProviderSection";
import AgentsSection from "./AgentsSection";
import SkillsSection from "./SkillsSection";
import SourcesSection from "./SourcesSection";
import ToolsSection from "./ToolsSection";
import McpSection, { type McpDraft } from "./McpSection";
import WebSearchSection from "./WebSearchSection";
import PermissionsSection, { type RuleDraft } from "./PermissionsSection";
import SyncSection from "./SyncSection";
import SessionsSection from "./SessionsSection";
import UpdateSection from "./UpdateSection";
import SettingsSidebar, {
  isSettingsSection,
  type SettingsSection,
} from "./SettingsSidebar";

/**
 * The Settings page: full-window layout with the application sidebar
 * transforming into the 5-group Settings navigation + global search rail, and
 * a full-width content island hosting the active section. Immediate save: every
 * control change writes the complete settings document (no save button, no
 * dirty state).
 */
export default function SettingsPage({
  onReturnToWorkspace,
  section: controlledSection,
  onSelectSection,
  embedded = false,
}: {
  onReturnToWorkspace: () => void;
  section?: SettingsSection;
  onSelectSection?: (section: SettingsSection) => void;
  /** When `true` (`App.tsx`), `SettingsSidebar` is mounted inside
   *  `LeftSidebarShell`, so `SettingsPage` renders only the content island. */
  embedded?: boolean;
}): ReactElement {
  const { settings, patch: update } = useSettingsDocument();
  const [localSection, setLocalSection] = useState<SettingsSection>("general");
  const section = controlledSection ?? localSection;
  const selectSection = onSelectSection ?? setLocalSection;

  const pendingSettingsSection = useAppMode((s) => s.pendingSettingsSection);
  const clearPendingSettingsSection = useAppMode(
    (s) => s.clearPendingSettingsSection,
  );
  useEffect(() => {
    if (pendingSettingsSection && isSettingsSection(pendingSettingsSection)) {
      selectSection(pendingSettingsSection);
      clearPendingSettingsSection();
    }
  }, [pendingSettingsSection, clearPendingSettingsSection, selectSection]);

  const focusTarget = useSettingsNavigation((s) => s.focusTarget);
  const lastHandledTokenRef = useRef<number | null>(null);
  useEffect(() => {
    if (!focusTarget) return;
    if (lastHandledTokenRef.current === focusTarget.token) return;
    lastHandledTokenRef.current = focusTarget.token;
    if (focusTarget.section !== section) {
      selectSection(focusTarget.section);
    }
    if (!focusTarget.controlId && !focusTarget.itemId && !focusTarget.reveal) {
      useSettingsNavigation.getState().clearFocusTarget();
    }
  }, [focusTarget, section, selectSection]);

  useEffect(
    () => () => {
      useSettingsNavigation.getState().clearFocusTarget();
    },
    [],
  );

  const [models, setModels] = useState<ModelDto[]>([]);
  const [providerStatuses, setProviderStatuses] = useState<
    Record<string, boolean>
  >({});
  const [knownProviders, setKnownProviders] = useState<KnownProvider[]>([]);
  const [budgets, setBudgets] = useState<
    Record<string, ProviderBudgetRowDto[] | undefined>
  >({});
  const [tools, setTools] = useState<string[]>([]);
  const [platform, setPlatform] = useState<string | null>(null);
  const [sandboxSupported, setSandboxSupported] = useState<boolean | null>(null);
  const [mcpDialog, setMcpDialog] = useState<McpDraft | null>(null);
  const [rulesDialog, setRulesDialog] = useState<RuleDraft | null>(null);

  const refreshProviderStatuses = (): void => {
    void listProviderStatuses()
      .then(setProviderStatuses)
      .catch(() => {});
  };

  useEffect(() => {
    listModels()
      .then((next) => {
        setModels(next);
        refreshProviderStatuses();
      })
      .catch(() => {});
    listTools()
      .then(setTools)
      .catch(() => {});
    void getAppInfo()
      .then((info) => {
        setPlatform(info.platform);
        useSettingsNavigation.getState().setPlatform(info.platform);
      })
      .catch(() => {
        setPlatform(null);
        useSettingsNavigation.getState().setPlatform(null);
      });
    void shellSandboxAvailable()
      .then(setSandboxSupported)
      .catch(() => setSandboxSupported(false));
    listKnownProviders()
      .then(setKnownProviders)
      .catch((error) => {
        console.error("loading the known-providers catalog failed", error);
        setKnownProviders([]);
      });
    getProviderBudget()
      .then((all) =>
        setBudgets(
          Object.fromEntries(all.map((dto) => [dto.providerId, dto.rows])),
        ),
      )
      .catch(() => {});
  }, []);

  const { thinkingLevelUnion, storedLevelOutsideUnion } = useMemo(
    () => resolveThinkingLevelOptions(models, settings?.defaultThinkingLevel),
    [models, settings?.defaultThinkingLevel],
  );

  const commitProviderField = (
    index: number,
    patch: Partial<ProviderConfig>,
  ) => {
    if (settings === null) return;
    const { nextSettings, providerId } = buildCommitProviderPatch(
      settings,
      index,
      patch,
    );
    update(nextSettings);
    void listModels(providerId)
      .then((next) => {
        setModels(next);
        refreshProviderStatuses();
      })
      .catch(() => {});
  };

  const addProvider = (template?: AddProviderTemplate) => {
    if (settings === null) return;
    const { nextSettings, addedId } = buildAddProviderPatch(settings, template);
    update(nextSettings);
    useModelCatalog
      .getState()
      .loadModels(addedId)
      .then(refreshProviderStatuses)
      .catch(() => {});
  };

  const removeProvider = (id: string) => {
    if (settings === null) return;
    update({ providers: settings.providers.filter((p) => p.id !== id) });
  };

  const toggleTool = (name: string) => {
    if (settings === null) return;
    const current = settings.enabledTools;
    const next = current.includes(name)
      ? current.filter((n) => n !== name)
      : [...current, name];
    update({ enabledTools: next });
  };

  const saveMcpServer = (name: string, entry: McpServerEntry) => {
    if (settings === null) return;
    update({ mcpServers: { ...settings.mcpServers, [name]: entry } });
    setMcpDialog(null);
  };

  const removeMcpServer = (name: string) => {
    if (settings === null) return;
    const mcpServers = { ...settings.mcpServers };
    delete mcpServers[name];
    update({ mcpServers });
  };

  const saveRule = (rule: AccessRule, replaces?: AccessRule) => {
    if (settings === null) return;
    const rules = settings.filePolicy?.rules ?? [];
    const index = replaces === undefined ? -1 : rules.indexOf(replaces);
    update({
      filePolicy: {
        ...settings.filePolicy,
        rules:
          index === -1
            ? [...rules, rule]
            : rules.map((r, i) => (i === index ? rule : r)),
      },
    });
    setRulesDialog(null);
  };

  const removeRule = (rule: AccessRule) => {
    if (settings === null) return;
    const rules = settings.filePolicy?.rules ?? [];
    update({
      filePolicy: {
        ...settings.filePolicy,
        rules: rules.filter((r) => r !== rule),
      },
    });
  };

  const refreshBudgetFor = (id: string): void => {
    getProviderBudget(id)
      .then((all) =>
        setBudgets(
          Object.fromEntries(all.map((dto) => [dto.providerId, dto.rows])),
        ),
      )
      .catch(() => {});
  };

  const refreshProvider = (id: string): Promise<void> => {
    refreshBudgetFor(id);
    return listModels(id)
      .then((next) => {
        setModels(next);
        refreshProviderStatuses();
      })
      .then(() =>
        listSessions(true).then((rows) =>
          useSessions.getState().mergeRefreshedSessionRows(rows),
        ),
      )
      .then(() => useModelCatalog.getState().loadModels(id))
      .catch(() => {});
  };

  const renderSection = (): ReactElement | null => {
    switch (section) {
      case "general":
        return (
          <GeneralSection
            settings={settings}
            models={models}
            onSave={update}
            onRunOnboarding={() => {
              onReturnToWorkspace();
              useOnboarding.getState().start(0);
            }}
          />
        );
      case "appearance":
        return <AppearanceSection settings={settings} onSave={update} />;
      case "notifications":
        return <NotificationsSection settings={settings} onSave={update} />;
      case "startup":
        return (
          <StartupSection
            settings={settings}
            onSave={update}
            platform={platform}
          />
        );
      case "modes":
        return <ModesSection settings={settings} onSave={update} />;
      case "spaces":
        return (
          <SpacesSection
            settings={settings}
            onSave={update}
            onNavigate={selectSection}
          />
        );
      case "chat":
        return (
          <ChatSection
            settings={settings}
            models={models}
            thinkingLevelUnion={thinkingLevelUnion}
            shellSandboxAvailable={platform === "linux"}
            shellSandboxSupported={sandboxSupported === true}
            onSave={update}
            onNavigate={selectSection}
          />
        );
      case "models":
        return (
          <ProviderSection
            settings={settings}
            models={models}
            providerStatuses={providerStatuses}
            knownProviders={knownProviders}
            onSave={update}
            thinkingLevelUnion={thinkingLevelUnion}
            storedLevelOutsideUnion={storedLevelOutsideUnion}
            onCommitField={commitProviderField}
            budgets={budgets}
            onRefresh={refreshProvider}
            onRemove={removeProvider}
            onAdd={addProvider}
            onNavigate={selectSection}
          />
        );
      case "agents":
        return (
          <AgentsSection
            settings={settings}
            models={models}
            tools={tools}
            thinkingLevelUnion={thinkingLevelUnion}
            onNavigate={selectSection}
          />
        );
      case "skills":
        return <SkillsSection onNavigate={selectSection} />;
      case "sources":
        return <SourcesSection />;
      case "tools":
        return (
          <ToolsSection
            settings={settings}
            tools={tools}
            onToggleTool={toggleTool}
            onResetAll={() => update({ enabledTools: [] })}
          />
        );
      case "mcp":
        return (
          <McpSection
            settings={settings}
            dialog={mcpDialog}
            setDialog={setMcpDialog}
            onSave={saveMcpServer}
            onRemove={removeMcpServer}
          />
        );
      case "web-search":
        return <WebSearchSection settings={settings} onSave={update} />;
      case "permissions":
        return (
          <PermissionsSection
            settings={settings}
            dialog={rulesDialog}
            setDialog={setRulesDialog}
            shellSandboxAvailable={platform === "linux"}
            shellSandboxSupported={sandboxSupported === true}
            onSave={update}
            onSaveRule={saveRule}
            onRemoveRule={removeRule}
            onNavigate={selectSection}
          />
        );
      case "sync":
        return <SyncSection settings={settings} onSave={update} />;
      case "sessions":
        return <SessionsSection onReturnToWorkspace={onReturnToWorkspace} />;
      case "updates":
        return <UpdateSection />;
    }
  };

  return (
    <div className="flex h-full min-w-0 flex-1">
      {!embedded && (
        <MenuPanel width={268}>
          <div className="flex h-full flex-col">
            <SettingsSidebar
              section={section}
              onSelectSection={selectSection}
              platform={platform}
            />
          </div>
        </MenuPanel>
      )}
      <section
        className="relative m-1 flex min-w-0 flex-1 flex-col overflow-hidden rounded-[20px] bg-chat"
        data-testid="settings-content"
      >
        <div className="flex-1 overflow-y-auto">
          <div className="w-full px-5 pb-10 pt-5">{renderSection()}</div>
        </div>
      </section>
    </div>
  );
}
