import { useSyncExternalStore } from "react";
import type { ReactElement } from "react";
import {
  BotIcon,
  Code2Icon,
  CpuIcon,
  DownloadIcon,
  FolderXIcon,
  GlobeIcon,
  LayersIcon,
  MessageSquareIcon,
  PaletteIcon,
  ServerIcon,
  Settings2Icon,
  WandSparklesIcon,
  // (total sync — Settings → Sync) The rail's row icon. `CloudUploadIcon` is the
  // lucide spelling of the same glyph the section's own enable row uses, so the rail
  // and the panel name the same thing rather than two similar ones.
  CloudUploadIcon,
} from "lucide-react";

import { MutedCaption } from "@/components/MutedCaption";
import {
  getUpdatePending,
  subscribe as subscribeUpdateStore,
} from "@/lib/updateStore";
import { SettingsSidebarButton } from "./primitives";

/**
 * The Settings section discriminator, ordered into four logical groups:
 * App basics → AI & Tools → Modes & Access → System.
 *
 * `"sessions"` is the short slug; its rendered label is `"Detached sessions"`
 * so it never collides with the Spaces sidebar's `"Sessions"` header.
 */
export type SettingsSection =
  | "general"
  | "appearance"
  | "models"
  | "agents"
  | "skills"
  | "mcp"
  | "web-search"
  | "modes"
  | "permissions"
  | "chat"
  | "sessions"
  | "updates"
  | "sync";

const SETTINGS_SECTION_IDS: ReadonlySet<string> = new Set<SettingsSection>([
  "general",
  "appearance",
  "models",
  "agents",
  "skills",
  "mcp",
  "web-search",
  "modes",
  "permissions",
  "chat",
  "sessions",
  "updates",
  "sync",
]);

export function isSettingsSection(value: string): value is SettingsSection {
  return SETTINGS_SECTION_IDS.has(value);
}

interface SidebarGroup {
  label: string;
  /** The rows of one group, in render order. Exported because the ORDER is the
   *  claim `SettingsPage.test.tsx` pins through the DOM (`nav button` in order),
   *  and a DOM walk is the weaker form of that evidence: it proves the rows render,
   *  not that the list they came from is the list a reader would find by reading
   *  this file. `App.mail.test.tsx` read the same thing through the sidebar's own
   *  list until the email surface went, and this is the surviving door onto it. */
  items: readonly {
    id: SettingsSection;
    label: string;
    icon: typeof Settings2Icon;
  }[];
}


const SIDEBAR_GROUPS: readonly SidebarGroup[] = [
  {
    label: "App",
    items: [
      { id: "general", label: "General", icon: Settings2Icon },
      { id: "appearance", label: "Appearance", icon: PaletteIcon },
    ],
  },
  {
    label: "AI & Tools",
    items: [
      { id: "models", label: "Models", icon: CpuIcon },
      { id: "agents", label: "Agents", icon: BotIcon },
      { id: "skills", label: "Skills", icon: WandSparklesIcon },
      { id: "mcp", label: "MCP", icon: ServerIcon },
      { id: "web-search", label: "Web search", icon: GlobeIcon },
    ],
  },
  {
    label: "Modes",
    items: [
      { id: "modes", label: "Modes", icon: LayersIcon },
      { id: "permissions", label: "Spaces", icon: Code2Icon },
      { id: "chat", label: "Chat", icon: MessageSquareIcon },
    ],
  },
  {
    label: "System",
    items: [
      { id: "sessions", label: "Detached sessions", icon: FolderXIcon },
      { id: "updates", label: "Updates", icon: DownloadIcon },
      // (total sync — Settings → Sync) LAST IN "System", AFTER `updates`, which is the
      // order the plan fixes and the order `SettingsPage.test.tsx`'s nav-label array
      // pins through the DOM. The THREE enumerations in this file — the union,
      // `SETTINGS_SECTION_IDS` and this list — have to move together: the union and
      // the set are what make `isSettingsSection` true for the value, and this list is
      // what makes the row render at all. A row in this list and not in the set is a
      // `pendingSettingsSection` that is silently dropped; a value in the set and not
      // here is a section reachable only by hand.
      { id: "sync", label: "Sync", icon: CloudUploadIcon },
    ],
  },
];

/** The whole navigation rail as DATA — group label then its rows, in order.
 *
 *  `SIDEBAR_GROUPS`'s ONLY other reader. Exported because the rail's ORDER is a
 *  claim a test should be able to read off the list rather than off the DOM: a
 *  `nav button` walk proves the rows render, not that the list a reader finds in
 *  this file is the list that rendered. A deleted alias would be a silent gap, so
 *  it is a `const` re-binding of the same array and nothing else. */
export const SIDEBAR_GROUPS_DATA = SIDEBAR_GROUPS;

export interface SettingsSidebarProps {
  section: SettingsSection;
  onSelectSection: (section: SettingsSection) => void;
}

/**
 * The Settings navigation rail — mounted inside `LeftSidebarShell` under the
 * `ModeSwitcher` (matching `SpacesList` and `ChatSidebar`) so
 * opening Settings never renders two sidebars side by side.
 */
export default function SettingsSidebar({
  section,
  onSelectSection,
}: SettingsSidebarProps): ReactElement {
  // The Updates entry's dot (ADR 0121): reads the shared store directly so it
  // stays in sync with the Settings button indicator regardless of host.
  const updatePending = useSyncExternalStore(
    subscribeUpdateStore,
    getUpdatePending,
  );

  return (
    <nav
      data-testid="settings-sidebar"
      aria-label="Settings sections"
      className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-3 py-3"
    >
      {SIDEBAR_GROUPS.map((group) => (
        <div key={group.label} className="flex flex-col gap-1">
          <MutedCaption className="px-3.5 pb-0.5 text-[11px] font-semibold uppercase tracking-[0.06em]">
            {group.label}
          </MutedCaption>
          {group.items.map((item) => (
            <SettingsSidebarButton
              key={item.id}
              icon={item.icon}
              label={item.label}
              active={section === item.id}
              indicator={item.id === "updates" ? updatePending : false}
              onClick={() => onSelectSection(item.id)}
            />
          ))}
        </div>
      ))}
    </nav>
  );
}
