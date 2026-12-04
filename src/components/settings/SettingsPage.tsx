import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import type { ReactElement } from "react";
import {
  BotIcon,
  CpuIcon,
  DownloadIcon,
  FolderXIcon,
  GlobeIcon,
  MailIcon,
  PaletteIcon,
  ServerIcon,
  Settings2Icon,
  ShieldIcon,
  WandSparklesIcon,
} from "lucide-react";

import { getAppInfo } from "@/lib/version";
import {
  getProviderBudget,
  listKnownProviders,
  listModels,
  listSessions,
  listTools,
  shellSandboxAvailable,
  type AccessRule,
  type McpServerEntry,
  type ModelDto,
  type ProviderBudgetRowDto,
  type ProviderConfig,
  type KnownProvider,
} from "@/lib/tauri";
import {
  buildAddProviderPatch,
  buildCommitProviderPatch,
  resolveThinkingLevelOptions,
  type AddProviderTemplate,
} from "@/lib/providerSettings";
import { MenuPanel } from "@/components/MenuPanel";
import { SettingsSidebarButton } from "./primitives";
import { getUpdatePending, subscribe as subscribeUpdateStore } from "@/lib/updateStore";
import { useSettingsDocument } from "@/hooks/useSettingsDocument";
import { useSessions } from "@/store/sessions";
import { useModelCatalog } from "@/store/modelCatalog";
import { useOnboarding } from "@/store/onboarding";
import { useAppMode } from "@/store/appMode";
import GeneralSection from "./GeneralSection";
import AppearanceSection from "./AppearanceSection";
import ProviderSection from "./ProviderSection";
import AgentsSection from "./AgentsSection";
import SkillsSection from "./SkillsSection";
import UpdateSection from "./UpdateSection";
import McpSection, { type McpDraft } from "./McpSection";
import PermissionsSection, { type RuleDraft } from "./PermissionsSection";
import WebSearchSection from "./WebSearchSection";
import SessionsSection from "./SessionsSection";
import EmailSection from "./EmailSection";

/**
 * The section discriminator. `"sessions"` is the SHORT slug and it is never
 * rendered — the nav label is `Detached sessions`, which is what the user reads
 * (the section lists only sessions with no open Space, so a nav entry called
 * `Sessions` would promise the full list and show a partial one; and a button
 * whose text were exactly `Sessions` would collide with `App.test.tsx`'s pin
 * that the workspace UNMOUNTS while Settings is open).
 */
type Section =
  | "general"
  | "appearance"
  | "models"
  | "agents"
  | "skills"
  | "mcp"
  | "permissions"
  | "sessions"
  | "web-search"
  | "email"
  | "updates";

/**
 * The settings page (the approved ZCode-parity design, spec §1/§4): a full
 * content-area view — a 268px **Menu panel** (the eight sections: General /
 * Appearance / Providers / MCP / Permissions / Detached sessions / Web search /
 * Updates) + the active section's content, as TWO islands side by side on the
 * chrome plane (ADR 0097). It is NOT a sidebar and the nav is not a
 * dividered-off column: the 8px frame gap between the two islands is what
 * separates them. Immediate save: a control change → `saveSettings` with the
 * COMPLETE document (text fields commit on blur/Enter; no save button, no dirty
 * state).
 *
 * THE PAGE OWNS NO EXIT. It is a view `App` mounts beside the permanent Session
 * list, and the Session list's command strip is the view switcher (N1): the
 * pressed **Settings** door toggles this view off and any **Session** row leaves it.
 * `onReturnToWorkspace` is therefore NOT a Back handler — it exists for exactly one
 * consumer, `SessionsSection`'s Reopen Space, which must land the user on the tab it
 * just re-opened rather than on a Settings page whose transcript is elsewhere.
 */
export default function SettingsPage({
  onReturnToWorkspace,
}: {
  onReturnToWorkspace: () => void;
}): ReactElement {
  // THE settings document, from its one owner (`useSettingsDocument`): the store,
  // loaded on mount, saved + re-applied by `patch`. The page used to keep a second
  // copy of it in `useState` and mirror it into the store by hand at two sites, so
  // within this screen two things owned one document (finding 13a).
  const { settings, patch: update } = useSettingsDocument();
  const [section, setSection] = useState<Section>("general");
  const pendingSettingsSection = useAppMode((s) => s.pendingSettingsSection);
  const clearPendingSettingsSection = useAppMode(
    (s) => s.clearPendingSettingsSection,
  );
  useEffect(() => {
    if (pendingSettingsSection === "email") {
      setSection("email");
      clearPendingSettingsSection();
    }
  }, [pendingSettingsSection, clearPendingSettingsSection]);
  // The Updates entry's dot (ADR 0121): the SHARED store's pending-offer bit, so
  // it reads the same truth the Settings door does, whichever view is mounted.
  const updatePending = useSyncExternalStore(subscribeUpdateStore, getUpdatePending);
  const [models, setModels] = useState<ModelDto[]>([]);
  // The known-providers catalog (ADR 0024 — the Models section's quick-add
  // data source; `[]` = not loaded / the load failed).
  const [knownProviders, setKnownProviders] = useState<KnownProvider[]>([]);
  /**
   * The spend/budget rows by PROVIDER id (issue #132). `get_provider_budget` is
   * a BULK read — it answers EVERY provider's rows in one call, so this map is
   * built from that single response by `providerId`. An id with no entry means
   * not fetched / fetch failed / that provider has no rows, and the row renders
   * NOTHING (a missing figure is never `$0.00` — `moneyOf`'s rule).
   */
  const [budgets, setBudgets] = useState<
    Record<string, ProviderBudgetRowDto[] | undefined>
  >({});
  // The native harness's tool names (the enabled-tools checkbox list).
  const [tools, setTools] = useState<string[]>([]);
  // (ADR 0030) The OS the app runs on — the Shell `Sandboxed` tier is
  // Landlock, i.e. Linux only, so the option is hidden elsewhere. `null`
  // until the load lands (treated as "not offered": an option is never
  // shown on an assumption).
  const [platform, setPlatform] = useState<string | null>(null);
  // (ADR 0030 Task 5) Whether THIS kernel can confine a shell (the
  // `shell_sandbox_available` probe). On Linux `false` greys the tier out
  // with the reason (confined commands fail closed here — offering it as a
  // live choice would be a lie). `null` until the load lands, treated as
  // unsupported: never advertise a capability on an assumption.
  const [sandboxSupported, setSandboxSupported] = useState<boolean | null>(null);
  // The MCP add/edit dialog draft (`null` = closed — a fresh draft per open
  // so a Cancel never leaks the draft into the next open).
  const [mcpDialog, setMcpDialog] = useState<McpDraft | null>(null);
  // The rules add/edit dialog draft (`null` = closed — a fresh draft per open,
  // the MCP dialog's pattern).
  const [rulesDialog, setRulesDialog] = useState<RuleDraft | null>(null);

  useEffect(() => {
    // The page's own picker data — NOT the settings document, which
    // `useSettingsDocument` loads through the store. Each fetch degrades to its
    // own empty/not-offered value: a section is never built on an assumption.
    listModels()
      .then(setModels)
      .catch(() => {});
    listTools()
      .then(setTools)
      .catch(() => {});
    void getAppInfo()
      .then((info) => setPlatform(info.platform))
      .catch(() => setPlatform(null));
    void shellSandboxAvailable()
      .then(setSandboxSupported)
      .catch(() => setSandboxSupported(false));
    listKnownProviders()
      .then(setKnownProviders)
      .catch((error) => {
        console.error("loading the known-providers catalog failed", error);
        setKnownProviders([]);
      });
    // The spend/budget ledger (issue #132) — a PAGE-level fetch, deliberately NOT
    // an App boot fetch. `src/App.test.tsx` mocks the barrel by spreading
    // `vi.importActual`, so a boot fetch it does not mock resolves to the REAL
    // wrapper, rejects, and reddens tests that have nothing to do with budgets (the
    // AGENTS.md trap). This call is id-less — `get_provider_budget` answers the
    // WHOLE ledger, so it needs no `providers` dependency — and the `.catch` is
    // synchronous and total: an absent ledger (or a rejected read) leaves the map
    // empty and every row renders no figure. The background poller
    // (`BUDGET_POLL_INTERVAL_MILLIS`) keeps the ledger warm, so a plain read at
    // mount is the right call — no forced tick.
    getProviderBudget()
      .then((all) =>
        setBudgets(Object.fromEntries(all.map((dto) => [dto.providerId, dto.rows]))),
      )
      .catch(() => {});
  }, []);

  const { thinkingLevelUnion, storedLevelOutsideUnion } = useMemo(
    () => resolveThinkingLevelOptions(models, settings?.defaultThinkingLevel),
    [models, settings?.defaultThinkingLevel],
  );

  const commitProviderField = (index: number, patch: Partial<ProviderConfig>) => {
    if (settings === null) return;
    const { nextSettings, providerId } = buildCommitProviderPatch(
      settings,
      index,
      patch,
    );
    update(nextSettings);
    void listModels(providerId).then(setModels).catch(() => {});
  };

  const addProvider = (template?: AddProviderTemplate) => {
    if (settings === null) return;
    const { nextSettings, addedId } = buildAddProviderPatch(settings, template);
    update(nextSettings);
    useModelCatalog.getState().loadModels(addedId).catch(() => {});
  };

  const removeProvider = (id: string) => {
    if (settings === null) return;
    // No catalog refresh here, deliberately: the picker filters the store's
    // `models` against the CONFIGURED providers (`settings.providers`), and
    // `patch` publishes the new provider list to `useSettings` synchronously — so
    // the removed provider's rows drop out of every picker on the next render
    // with no network call. The stale rows the store still holds are never
    // rendered for an unconfigured provider, and a re-fetch could only return
    // them again.
    update({ providers: settings.providers.filter((p) => p.id !== id) });
  };

  /** Toggle one tool in the enabled-tools list (immediate save — the CHECKED
   * names are the saved list; `[]` = all tools). */
  const toggleTool = (name: string) => {
    if (settings === null) return;
    const current = settings.enabledTools;
    const next = current.includes(name)
      ? current.filter((n) => n !== name)
      : [...current, name];
    update({ enabledTools: next });
  };

  /** Save an MCP server (the dialog's Save — immediate save, the provider pattern). */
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

  /** Save one rule (the dialog's Save — immediate save, the provider pattern).
   * Always composes over `settings.filePolicy` (spread), so an existing `rules`
   * list is never dropped by an add/edit/remove. (Composes over the RENDERED
   * `settings`, not a ref — the two-write interleave pin in
   * `SettingsPage.test.tsx` makes that window observable.)
   *
   * `replaces` is the rule an EDIT started from (the store's own object,
   * carried on the draft — there is no rule id, and the dialog's Save builds a
   * FRESH `{path, direction, decision}`, so the fresh triple cannot locate the
   * rule it replaces). An add omits it and appends. */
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

  /**
   * Ask for a fresh budget read for ONE provider (issue #132).
   * `get_provider_budget`'s `forceRefresh` parameter carries a PROVIDER ID, not
   * a boolean — passing the id runs one bounded budget tick for that provider
   * and then answers the WHOLE ledger, which is re-mapped by `providerId`.
   * Deliberately fire-and-forget with its own total `.catch`: the row refresh's
   * contract is the model catalog + the session windows, and a budget hop that
   * fails must not fail the refresh the user asked for.
   */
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
    // The budget ledger rides the same refresh (fire-and-forget, own `.catch` —
    // see `refreshBudgetFor`), so it never joins this promise's outcome.
    refreshBudgetFor(id);
    return listModels(id)
      .then(setModels)
      .then(() =>
        // (#85) The refreshed window must reach STORED sessions too, not just
        // this page's list: a closed session's bar reads the row's
        // `contextUsage`, and `listSessions` is fetched once at boot, so without
        // this the corrected window would not appear until a restart. The merge
        // action deliberately touches only the per-id maps (never membership).
        listSessions(true).then((rows) =>
          useSessions.getState().mergeRefreshedSessionRows(rows),
        ),
      )
      .then(() =>
        // …and the shared catalog, which is what the subagent card's context %
        // reads. `forceRefresh` keeps the backend's own bypass in play (it is
        // what pushes the corrected window to LIVE sessions).
        useModelCatalog.getState().loadModels(id),
      )
      .catch(() => {});
  };

  const generalSection = (
    <GeneralSection
      settings={settings}
      models={models}
      tools={tools}
      onSave={update}
      onToggleTool={toggleTool}
      onRunOnboarding={() => {
        onReturnToWorkspace();
        useOnboarding.getState().start(0);
      }}
    />
  );

  const appearanceSection = (
    <AppearanceSection settings={settings} onSave={update} />
  );

  const modelsSection = (
    <ProviderSection
      settings={settings}
      models={models}
      knownProviders={knownProviders}
      onSave={update}
      thinkingLevelUnion={thinkingLevelUnion}
      storedLevelOutsideUnion={storedLevelOutsideUnion}
      onCommitField={commitProviderField}
      budgets={budgets}
      onRefresh={refreshProvider}
      onRemove={removeProvider}
      onAdd={addProvider}
    />
  );

  const agentsSection = (
    <AgentsSection
      settings={settings}
      models={models}
      tools={tools}
      thinkingLevelUnion={thinkingLevelUnion}
    />
  );

  const skillsSection = <SkillsSection />;

  const mcpSection = (
    <McpSection
      settings={settings}
      dialog={mcpDialog}
      setDialog={setMcpDialog}
      onSave={saveMcpServer}
      onRemove={removeMcpServer}
    />
  );

  const permissionsSection = (
    <PermissionsSection
      settings={settings}
      dialog={rulesDialog}
      setDialog={setRulesDialog}
      shellSandboxAvailable={platform === "linux"}
      shellSandboxSupported={sandboxSupported === true}
      onSave={update}
      onSaveRule={saveRule}
      onRemoveRule={removeRule}
    />
  );

  const webSearchSection = (
    <WebSearchSection settings={settings} onSave={update} />
  );

  const emailSection = <EmailSection />;

  // The Detached sessions section takes only `onReturnToWorkspace`: it reads the
  // sessions store directly (no new command, no new fetch — `App` loads the stored
  // rows at boot and `deleteSession` removes ids from all three lists). Reopen
  // Space leaves this page, and the page cannot leave itself — its PARENT owns the
  // view — so the exit is handed down rather than held here.
  const sessionsSection = (
    <SessionsSection onReturnToWorkspace={onReturnToWorkspace} />
  );

  // The Updates section takes no props: its version row reads `getAppInfo`
  // itself and its state machine is entirely local (no settings document is
  // involved — an update is not a preference).
  const updatesSection = <UpdateSection />;

  return (
    <div className="flex h-full min-w-0 flex-1">
      <MenuPanel width={268}>
        <div className="flex h-full flex-col">
          {/* `pt-3` is the top padding the deleted Back wrapper carried, and it
              is STILL load-bearing inside the island: `m-1` is a MARGIN, so it
              moves the painted surface away from its neighbours but buys nothing
              between that surface and its own first child. Without it the first
              section button runs into the island's rounded corner. */}
          <nav
            aria-label="Settings sections"
            className="flex-1 overflow-y-auto px-2 pb-3 pt-3"
          >
            <div className="space-y-1">
              <SettingsSidebarButton
                icon={Settings2Icon}
                label="General"
                active={section === "general"}
                onClick={() => setSection("general")}
              />
              <SettingsSidebarButton
                icon={PaletteIcon}
                label="Appearance"
                active={section === "appearance"}
                onClick={() => setSection("appearance")}
              />
              <SettingsSidebarButton
                icon={CpuIcon}
                label="Models"
                active={section === "models"}
                onClick={() => setSection("models")}
              />
              <SettingsSidebarButton
                icon={BotIcon}
                label="Agents"
                active={section === "agents"}
                onClick={() => setSection("agents")}
              />
              <SettingsSidebarButton
                icon={WandSparklesIcon}
                label="Skills"
                active={section === "skills"}
                onClick={() => setSection("skills")}
              />
              <SettingsSidebarButton
                icon={ServerIcon}
                label="MCP"
                active={section === "mcp"}
                onClick={() => setSection("mcp")}
              />
              <SettingsSidebarButton
                icon={ShieldIcon}
                label="Permissions"
                active={section === "permissions"}
                onClick={() => setSection("permissions")}
              />
              <SettingsSidebarButton
                icon={FolderXIcon}
                label="Detached sessions"
                active={section === "sessions"}
                onClick={() => setSection("sessions")}
              />
              <SettingsSidebarButton
                icon={GlobeIcon}
                label="Web search"
                active={section === "web-search"}
                onClick={() => setSection("web-search")}
              />
              <SettingsSidebarButton
                icon={MailIcon}
                label="Email"
                active={section === "email"}
                onClick={() => setSection("email")}
              />
              <SettingsSidebarButton
                icon={DownloadIcon}
                label="Updates"
                active={section === "updates"}
                indicator={updatePending}
                onClick={() => setSection("updates")}
              />
            </div>
          </nav>
        </div>
      </MenuPanel>
      {/* THE CONTENT ISLAND — the peer of the Menu panel on its right, so the
          8px frame gap between the two replaces the right-edge divider that used
          to divide them (ADR 0097). The `<section>` is the FRAME, not the
          scroller: `overflow-hidden` is what rounds the corners, so the scrolling
          moved one level down and everything below the fold stays reachable.
          `min-w-0` is load-bearing (a `flex-1` row child would otherwise refuse
          to shrink below its widest content); no `min-h-0` on either level,
          because `SidePane.tsx:210`/`:237` is the same shape — row child,
          `flex-col`, `overflow-hidden`, inner `flex-1 overflow-y-auto` — and
          carries neither. */}
      <section
        className="relative m-1 flex min-w-0 flex-1 flex-col overflow-hidden rounded-xl bg-chat"
        data-testid="settings-content"
      >
        <div className="flex-1 overflow-y-auto">
          <div className="w-full px-5 pb-8 pt-4">
            {section === "general"
              ? generalSection
              : section === "appearance"
                ? appearanceSection
                : section === "models"
                  ? modelsSection
                  : section === "agents"
                    ? agentsSection
                    : section === "skills"
                      ? skillsSection
                      : section === "mcp"
                    ? mcpSection
                    : section === "permissions"
                      ? permissionsSection
                      : section === "sessions"
                        ? sessionsSection
                        : section === "web-search"
                          ? webSearchSection
                          : section === "email"
                            ? emailSection
                            : updatesSection}
          </div>
        </div>
      </section>
    </div>
  );
}
