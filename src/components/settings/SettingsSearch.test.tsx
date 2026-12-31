import { describe, expect, it } from "vitest";
import { makeSettings } from "@/test/fixtures/settings";
import { searchSettings } from "./settingsSearch";

describe("searchSettings (global Settings search engine)", () => {
  it("returns empty results for blank queries", () => {
    expect(
      searchSettings({
        query: "   ",
        settings: makeSettings(),
        agents: [],
        skills: [],
      }),
    ).toEqual([]);
  });

  it("finds both Settings and Agent overrides for 'thinking'", () => {
    const settings = makeSettings({
      agentOverrides: {
        researcher: { thinking: "high" },
        reviewer: { thinking: "medium" },
      },
    });
    const groups = searchSettings({
      query: "thinking",
      settings,
      agents: [],
      skills: [],
    });

    const settingsGroup = groups.find((g) => g.id === "settings");
    expect(settingsGroup?.results.map((r) => r.label)).toContain(
      "Default thinking level",
    );
    expect(settingsGroup?.results.map((r) => r.label)).toContain(
      "Default Chat thinking level",
    );

    const agentGroup = groups.find((g) => g.id === "agent-overrides");
    expect(agentGroup?.results).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          label: "researcher",
          meta: "High",
          target: expect.objectContaining({
            section: "agents",
            itemId: "researcher",
            controlId: "agents.thinking",
          }),
        }),
        expect.objectContaining({
          label: "reviewer",
          meta: "Medium",
          target: expect.objectContaining({
            section: "agents",
            itemId: "reviewer",
            controlId: "agents.thinking",
          }),
        }),
      ]),
    );
  });

  it("surfaces providers, external harnesses (with Auto-approve warning), MCP servers, and skills", () => {
    const settings = makeSettings({
      providers: [
        {
          id: "litellm",
          name: "RIP Tokens!",
          baseUrl: "https://proxy.example/v1",
          apiKey: "k",
          api: "litellm",
        },
      ],
      externalHarnesses: [
        {
          id: "antigravity",
          name: "Antigravity",
          command: "agy",
          args: ["acp"],
          env: {},
          enabled: true,
          autoApprove: true,
          models: [],
        },
      ],
      mcpServers: {
        github: { url: "https://mcp.github.example" },
      },
    });

    const connGroups = searchSettings({
      query: "antigravity",
      settings,
      agents: [],
      skills: [],
    });
    expect(connGroups.find((g) => g.id === "connections")?.results[0]).toEqual(
      expect.objectContaining({
        label: "Antigravity",
        meta: "Auto-approve on",
        target: { section: "models", itemId: "harness:antigravity" },
      }),
    );

    const mcpGroups = searchSettings({
      query: "github",
      settings,
      agents: [],
      skills: [],
    });
    expect(mcpGroups.find((g) => g.id === "mcp")?.results[0]).toEqual(
      expect.objectContaining({
        label: "github",
        meta: "HTTP",
        target: {
          section: "mcp",
          itemId: "github",
          controlId: "mcp.server.github",
        },
      }),
    );

    const skillGroups = searchSettings({
      query: "backlog",
      settings,
      agents: [],
      skills: [
        {
          name: "add-idea-to-backlog",
          description: "Record an idea on the board",
          path: "/home/u/.agents/skills/add-idea-to-backlog/SKILL.md",
          dir: "/home/u/.agents/skills/add-idea-to-backlog",
          scope: "user",
          body: "",
          disableModelInvocation: false,
          shadowed: [],
        },
      ],
    });
    expect(skillGroups.find((g) => g.id === "skills")?.results[0]).toEqual(
      expect.objectContaining({
        label: "add-idea-to-backlog",
        meta: "Global",
        target: { section: "skills", itemId: "add-idea-to-backlog" },
      }),
    );
  });

  it("filters Linux-only compatibility settings by platform", () => {
    const onMac = searchSettings({
      query: "wayland",
      settings: makeSettings(),
      agents: [],
      skills: [],
      platform: "macos",
    });
    expect(onMac).toEqual([]);

    const onLinux = searchSettings({
      query: "wayland",
      settings: makeSettings(),
      agents: [],
      skills: [],
      platform: "linux",
    });
    expect(onLinux[0]?.results[0]).toEqual(
      expect.objectContaining({
        label: "Display backend",
        target: expect.objectContaining({
          section: "startup",
          controlId: "startup.linuxDisplayBackend",
        }),
      }),
    );
  });
});
