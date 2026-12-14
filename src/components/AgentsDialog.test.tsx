import { fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AgentDefinitionReportDto,
  AgentFrontmatterNote,
  AgentPermissionAction,
  AgentPermissionBlock,
  AgentPermissionRule,
  AgentPermissionRules,
  AgentToolKey,
  AgentOverrides,
  AppSettings,
  ModelDto,
  ShadowedAgent,
} from "../lib/tauri";
import AgentsDialog from "./AgentsDialog";
import { makeSettings } from "../test/fixtures";

/**
 * The dialog is PROP-DRIVEN (the fetch lives in `useAgentCatalog`, the save
 * lives in the mount), so this file needs NO IPC mock — the same shape
 * `SkillsDialog.test.tsx` has, including its local `skill()` / `shadow()`
 * factory pattern.
 */

function row(overrides: Partial<AgentDefinitionReportDto> = {}): AgentDefinitionReportDto {
  return {
    name: "scout",
    description: "Fast recon",
    scope: "space",
    path: "/p/.agents/agents/scout.md",
    // Every column `null` = nothing below the explicit `subagent` param speaks.
    file: { model: null, thinking: null, tools: null, permission: null },
    override: { model: null, thinking: null, tools: null, permission: null },
    effective: { model: null, thinking: null, tools: null, permission: null },
    source: {
      model: "parent",
      thinking: "parent",
      tools: "parent",
      permission: "parent",
    },
    shadowed: [],
    // The two issue #101 fields, at the wire's EMPTY value — the `shadowed: []`
    // precedent. `filePermission` is Rust `Option` (so `null`, always present,
    // never absent) and `frontmatterNotes` is a REQUIRED `Vec` that serializes as
    // `[]`. The ordinary row therefore renders no permission line at all.
    filePermission: null,
    frontmatterNotes: [],
    // (ADR 0126) REQUIRED like `frontmatterNotes`: Rust's `unwrap_or_default()`
    // always serializes the `Vec`, so an ordinary row's refusal is `[]` — and
    // `[]` is what tells the row to render the ordinary `runs:` caption.
    toolsRefused: [],
    ...overrides,
  };
}

/** One `ShadowedAgent` fixture: an entry the row above it EXCLUDED (ADR 0065).
 *  Its `name` EQUALS its winner's by construction (the name is the dedupe key),
 *  so a fixture must never invent an "unrelated" loser name. */
function shadow(overrides: Partial<ShadowedAgent> = {}): ShadowedAgent {
  return {
    name: "scout",
    path: "/u/.pi/agent/agents/scout.md",
    scope: "user",
    ...overrides,
  };
}

/** One pattern row of a declared `permission:` ruleset (the Rust
 *  `definition_permission::Rule`). NO `rename_all` on that struct, so the wire
 *  keys are `pattern` / `action` — and `action` is the lowercase verb. */
function rule(
  pattern: string,
  action: AgentPermissionAction,
): AgentPermissionRule {
  return { pattern, action };
}

/** One tool's ruleset (the Rust `definition_permission::Rules`).
 *  `whole_tool` is SNAKE_CASE on purpose: `Rules` carries no `rename_all`, so a
 *  struct-level camelCase on the parent DTO never reaches it. */
function rules(
  patterns: AgentPermissionRule[],
  wholeTool = false,
): AgentPermissionRules {
  return { patterns, whole_tool: wholeTool };
}

/** The whole-tool spelling (`bash: deny`): the Rust `Rules::whole_tool`
 *  constructor stores the catch-all `"*"` row AND sets `whole_tool: true`. */
function toolWide(action: AgentPermissionAction): AgentPermissionRules {
  return rules([rule("*", action)], true);
}

/** The whole declared block (the Rust `PermissionBlock`). `tools` is an ORDERED
 *  ARRAY OF PAIRS — Rust serializes `Vec<(ToolKey, Rules)>` as a 2-element
 *  array, not an object — so a fixture builds the pair, never a map literal. */
function block(
  tools: [AgentToolKey, AgentPermissionRules][],
): AgentPermissionBlock {
  return { tools };
}

/** One announce note (the Rust `definition_permission::FrontmatterNote`).
 *  EXTERNALLY tagged — the wire form is `{"unknownKey":"mode"}`, one object
 *  keyed by the camelCase variant name, NOT `{kind:"unknownKey", value:"mode"}`
 *  (an internally-tagged enum cannot carry a bare `String` payload; serde would
 *  fail at RUNTIME on the first wire send). */
function note(
  kind:
    | "unknownKey"
    | "unrecognizedToolKey"
    | "unsupportedUnvalidatedMatcher"
    | "unknownAction",
  value: string,
): AgentFrontmatterNote {
  return { [kind]: value } as AgentFrontmatterNote;
}

const MODELS: ModelDto[] = [
  {
    id: "Qwen3.8",
    provider: "tama",
    contextWindow: 200_000,
    supportsThinking: true,
    thinkingLevels: ["high", "medium", "low"],
    supportsTools: true,
    selectable: true,
  },
  {
    id: "GPT-5",
    provider: "openai",
    contextWindow: 400_000,
    supportsThinking: false,
    thinkingLevels: [],
    supportsTools: true,
    selectable: true,
  },
];

const TOOLS = ["read_file", "grep"];

/**
 * The settings document for this dialog: the shared `makeSettings` fixture with
 * the two fields this file's rows are written against — a default model and the
 * `tama` **Provider** that `MODELS` above belongs to (a row's stale-override cue
 * resolves its pinned `provider/id` against this list, so the provider has to be
 * configured or every model in the catalog reads as stale).
 *
 * The 22-field literal this replaces was the exact duplication
 * `src/test/fixtures/settings.ts` exists to end: `AppSettings` has no optional
 * top-level field, so a hand-copied document silently misses any field the real
 * type later gains.
 */
function settings(overrides: Partial<AppSettings> = {}): AppSettings {
  return makeSettings({
    defaultModel: "tama/Qwen3.8",
    providers: [
      {
        id: "tama",
        name: "Tama",
        baseUrl: "https://example.test",
        apiKey: "",
        api: "openai-completions",
      },
    ],
    ...overrides,
  });
}

/**
 * A stand-in for the MOUNT: it holds the settings document in state and applies
 * the dialog's `onPatch` the way `SpacesList` does (save + `setSettings`), so the
 * dialog re-renders with what it just wrote. Needed for the tests that assert a
 * LABEL changes as a side effect of a write (ADR 0067's "Inherits parent tools"
 * after the last tick goes away) — the dialog itself is prop-driven and holds no
 * write state, so no single-`render` test can see that transition.
 */
function renderControlled(props: {
  rows: AgentDefinitionReportDto[];
  agentOverrides: AgentOverrides;
  /** The app-wide enabled-tool filter; `[]` (the default) = all enabled. */
  enabledTools?: string[];
}): { patches: AgentOverrides[] } {
  const patches: AgentOverrides[] = [];
  function Harness() {
    const [overrides, setOverrides] = useState<AgentOverrides>(
      props.agentOverrides,
    );
    return (
      <AgentsDialog
        rows={props.rows}
        noSpaceOpen={false}
        settings={settings({
          agentOverrides: overrides,
          enabledTools: props.enabledTools ?? [],
        })}
        models={MODELS}
        tools={TOOLS}
        onPatch={(next) => {
          patches.push(next);
          setOverrides(next);
        }}
        onClose={() => {}}
      />
    );
  }
  render(<Harness />);
  return { patches };
}

/** Open a dialog-opened-inside-the-dialog (the model picker) — the LAST
 *  `[data-slot=dialog-content]` node, since Radix mounts it after the Agents
 *  dialog's own content. */
function innerDialog(): HTMLElement {
  const nodes = document.querySelectorAll("[data-slot=dialog-content]");
  return nodes[nodes.length - 1] as HTMLElement;
}

function openDialog(props: {
  rows?: AgentDefinitionReportDto[];
  agentOverrides?: AgentOverrides;
  noSpaceOpen?: boolean;
  /** The catalog the per-agent model picker lists. Defaults to `MODELS`. */
  models?: ModelDto[];
  /** The app-wide enabled-tool filter (`settings.enabledTools`). Defaults to
   *  `[]`, which is the REAL default and means "every tool enabled" — the case
   *  that must mark nothing. */
  enabledTools?: string[];
} = {}) {
  // The spies are always created here (the callers only ever want a fresh one),
  // which also keeps the return type a `Mock` rather than a union with a bare
  // function — `onPatch.mock.calls` needs the `Mock` half.
  const onPatch = vi.fn();
  const onClose = vi.fn();
  render(
    <AgentsDialog
      rows={props.rows ?? [row()]}
      noSpaceOpen={props.noSpaceOpen ?? false}
      settings={settings({
        agentOverrides: props.agentOverrides ?? {},
        enabledTools: props.enabledTools ?? [],
      })}
      models={props.models ?? MODELS}
      tools={TOOLS}
      onPatch={onPatch}
      onClose={onClose}
    />,
  );
  return { onPatch, onClose };
}

/** The `<label>` wrapping one tool checkbox — the node the unchecked-tool mark
 *  must land INSIDE, because the mark is only honest when it reads as belonging
 *  to that one verb (a caption elsewhere in the row would not say WHICH name it
 *  qualifies). */
function toolLabel(name: string): HTMLElement {
  const checkbox = screen.getByRole("checkbox", {
    name: `Override tool ${name} for scout`,
  });
  const label = checkbox.closest("label");
  if (label === null) throw new Error(`no <label> wraps the ${name} checkbox`);
  return label as HTMLElement;
}

/** Every node carrying the unchecked-tool mark, so a test can pin BOTH "the one
 *  verb is marked" and "the other is not" without a substring that could match a
 *  tool name (`grep` is also a shell verb, so a looser regex is a trap).
 *  INNERMOST nodes only — every ancestor of the mark's own element also
 *  "contains" the string, and counting those would make a single mark read as
 *  four. */
function marks(): HTMLElement[] {
  const all = Array.from(
    document.querySelectorAll<HTMLElement>("*"),
  ).filter((node) => node.textContent?.includes(UNCHECKED_MARK) ?? false);
  return all.filter(
    (node) => !all.some((other) => other !== node && node.contains(other)),
  );
}

/** The wording `agentLabels.toolsNotEnabledLabel` produces — quoted HERE rather
 *  imported so the test fails if the string moves out of `agentLabels.ts` into a
 *  component, which is what the "one home for the wording" rule forbids. */
const UNCHECKED_MARK = "disabled in Settings";

/** The wording `agentLabels.toolsRefusedLabel` produces, for the same reason and
 *  with the same consequence: it is quoted, so a string that moves into
 *  `AgentRow.tsx` reddens. Its tail is `UNCHECKED_MARK` VERBATIM — the two
 *  strings share one home (`toolsRefusedLabel` calls `toolsNotEnabledLabel`), so
 *  this constant is BUILT from the other rather than a second copy of the words,
 *  which is what stops the refusal and the checkbox mark from drifting apart.
 *  `grep` is the dropped verb the three tests below pass. */
const REFUSED_MARK = `runs nothing — every tool it named is ${UNCHECKED_MARK}: grep`;

/** The Tools field's own line (the `div` its label spans head). */
function toolsLine(): HTMLElement {
  return screen.getByText("Tools").closest("div") as HTMLElement;
}

/** The columns the three refusal tests share: a `tools:` list of the one verb
 *  the gate emptied, supplied by the File rung. `effective` is the only column
 *  that differs between them — the refused rows launch with NOTHING (`[]`), the
 *  unrefused one launches with the verb — so it is the parameter. */
const toolsColumns = (
  effective: string[] | null,
): Pick<AgentDefinitionReportDto, "file" | "effective" | "source"> => ({
  file: { model: null, thinking: null, tools: ["grep"], permission: null },
  effective: { model: null, thinking: null, tools: effective, permission: null },
  source: { model: "parent", thinking: "parent", tools: "file", permission: "parent" },
});

beforeEach(() => {
  // `Element.prototype.scrollIntoView` is NOT stubbed here any more — jsdom has
  // no layout and Radix's `Select` throws on the focus-first-option scroll, so
  // `src/test/setup.tsx` installs the shared stub for every component test
  // (Task B4a). This file used to carry its own copy of it.
  document.body.innerHTML = "";
});

describe("AgentsDialog", () => {
  it("renders_one_row_per_definition_with_name_and_description", async () => {
    openDialog({
      rows: [
        row(),
        row({
          name: "builder",
          description: "",
          path: "/p/.agents/agents/builder.md",
        }),
      ],
    });
    expect(await screen.findByText("scout")).toBeTruthy();
    expect(screen.getByText("Fast recon")).toBeTruthy();
    expect(screen.getByText("builder")).toBeTruthy();
  });

  it("a_user_scope_row_carries_the_global_cue_and_a_space_scope_row_does_not", async () => {
    // TWO SEPARATE renders (as in `SkillsDialog.test.tsx`): one render with
    // both scopes makes `queryByText("global")` ambiguous.
    const user = render(
      <AgentsDialog
        rows={[row({ scope: "user" })]}
        noSpaceOpen={false}
        settings={settings()}
        models={MODELS}
        tools={TOOLS}
        onPatch={vi.fn()}
        onClose={() => {}}
      />,
    );
    expect(await screen.findByText("global")).toBeTruthy();
    user.unmount();
    render(
      <AgentsDialog
        rows={[row({ scope: "space" })]}
        noSpaceOpen={false}
        settings={settings()}
        models={MODELS}
        tools={TOOLS}
        onPatch={vi.fn()}
        onClose={() => {}}
      />,
    );
    expect(await screen.findByText("scout")).toBeTruthy();
    expect(screen.queryByText("global")).toBeNull();
  });

  it("each_field_prints_the_layer_that_supplied_it", async () => {
    // ADR 0068: the layer comes from the Rust resolver (`source`), and the
    // `parent` rung reads `Inherits parent` — NOT "the child will inherit",
    // because a dispatch that passes `model:` still overrides this row.
    openDialog({
      agentOverrides: { scout: { model: "tama/Qwen3.8" } },
      rows: [
        row({
          override: { model: "tama/Qwen3.8", thinking: null, tools: null, permission: null },
          file: { model: "openai/GPT-5", thinking: "low", tools: null, permission: null },
          effective: {
            model: "tama/Qwen3.8",
            thinking: "low",
            tools: null,
            permission: null,
          },
          source: {
            model: "override",
            thinking: "file",
            tools: "parent",
            permission: "parent",
          },
        }),
      ],
    });
    await screen.findByText("scout");
    // Each of the three fields prints its OWN value and the layer that supplied
    // it — read off the field's own line, because "which layer" is a per-field
    // fact (a row can take its model from the override and its thinking from the
    // file). The source labels are queried EXACT, and the component's CONTEXT
    // columns are deliberately worded `runs …` / `in the file …` rather than
    // `override:` / `file:` — otherwise a column header would satisfy these
    // queries on its own and the test could not fail.
    const modelLine = screen.getByText("Model").closest("div")!;
    expect(modelLine.textContent).toContain("tama/Qwen3.8");
    expect(within(modelLine as HTMLElement).getByText("override")).toBeTruthy();
    const thinkingLine = screen.getByText("Thinking").closest("div")!;
    expect(thinkingLine.textContent).toContain("low");
    expect(
      within(thinkingLine as HTMLElement).getByText("file"),
    ).toBeTruthy();
    // ADR 0068's `parent` rung, worded for what it means: nothing below the
    // explicit `subagent` param spoke — NOT "the child will inherit". ADR 0067
    // requires this one be a labelled sentence, not a silent empty picker.
    expect(screen.getByText("Inherits parent tools")).toBeTruthy();
    // And the two labels above are NOT satisfied by a column header: the same
    // row's Tools line reports the `parent` layer for a field nothing speaks.
    const toolsLine = screen.getByText("Tools").closest("div")!;
    expect(
      within(toolsLine as HTMLElement).queryByText("override"),
    ).toBeNull();
  });

  it("picking_a_model_calls_onPatch_with_only_that_entry_changed", async () => {
    const { onPatch } = openDialog({
      agentOverrides: { plan: { thinking: "high" } },
    });
    fireEvent.click(screen.getByRole("button", { name: "Model for scout" }));
    fireEvent.click(await screen.findByText("GPT-5"));
    expect(onPatch).toHaveBeenCalledWith({
      plan: { thinking: "high" },
      scout: { model: "openai/GPT-5" },
    });
  });

  it("picking_Inherits_DELETES_the_model_key", async () => {
    // ADR 0067: "clear this override" means the key is ABSENT — not `null`, not
    // an `undefined`-valued key that only looks absent until something else
    // serialises it.
    const { onPatch } = openDialog({
      agentOverrides: { scout: { model: "tama/Qwen3.8" } },
    });
    fireEvent.click(screen.getByRole("button", { name: "Model for scout" }));
    fireEvent.click(within(innerDialog()).getByText("Inherits"));
    const next = onPatch.mock.calls[0][0] as AgentOverrides;
    expect(next.scout).toBeUndefined();
    expect("scout" in next).toBe(false);
    expect(JSON.stringify(next)).toBe("{}");
  });

  it("clearing_the_last_field_removes_the_agent_entry_entirely", async () => {
    // The entry holds ONLY a thinking level; clearing it must not leave
    // `{ scout: {} }` behind — an entry that claims to be an override while
    // saying nothing (ADR 0067).
    const { onPatch } = openDialog({
      agentOverrides: { scout: { thinking: "high" } },
    });
    fireEvent.click(
      await screen.findByRole("combobox", { name: "Thinking for scout" }),
    );
    fireEvent.click(await screen.findByRole("option", { name: "Inherits" }));
    const next = onPatch.mock.calls[0][0] as AgentOverrides;
    expect(next).toEqual({});
    expect("scout" in next).toBe(false);
  });

  it("unticking_every_tool_renders_Inherits_parent_tools_and_writes_NO_tools_key", async () => {
    // ADR 0067's UI consequence: with nothing ticked the row reads
    // `Inherits parent tools`, because writing no key is what unticking
    // everything DOES. An empty picker that read "no tools" would be a lie
    // users act on — no override can give a child zero tools.
    //
    // Rendered through `renderControlled`, because the LABEL half of this name
    // is a transition: the row can only read `Inherits parent tools` AFTER the
    // write has landed in the document it is handed, and the dialog is
    // prop-driven (no write state of its own).
    const { patches } = renderControlled({
      rows: [
        row({
          override: { model: null, thinking: null, tools: ["read_file", "grep"], permission: null },
          effective: { model: null, thinking: null, tools: ["read_file"], permission: null },
          source: { model: "parent", thinking: "parent", tools: "override", permission: "parent" },
        }),
      ],
      agentOverrides: { scout: { tools: ["read_file", "grep"] } },
    });
    expect(screen.queryByText("Inherits parent tools")).toBeNull();
    // Unticking ONE of two leaves the other (the picker edits the override's
    // list, so a narrowing write is a plain set).
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Override tool read_file for scout" }),
    );
    expect(patches[0]).toEqual({ scout: { tools: ["grep"] } });
    // The LAST one goes: no `tools` key is written at all (ADR 0067 — an empty
    // list contributes nothing, so "no key" and "no tools" are the same fact and
    // the row must say the first one).
    fireEvent.click(
      screen.getByRole("checkbox", { name: "Override tool grep for scout" }),
    );
    expect(patches[1]).toEqual({});
    // …and the row now says what that means.
    expect(await screen.findByText("Inherits parent tools")).toBeTruthy();
  });

  // -------------------------------------------------------------------------
  // The unchecked-tool mark.
  //
  // The checkbox catalog is `listTools()` — the FULL composed list, fetched in
  // `SpacesList` and handed down — so under the enabled-tools gate a verb the
  // user unchecked in **Settings** still appears here, ticked or untickable, and
  // is silently inert in a dispatch. The enabled set is not fetched for this
  // modal: it is ALREADY in the document the dialog is handed
  // (`settings.enabledTools`). These pins hold the rendering honest: the mark is
  // shown for a name the user unchecked, withheld for `[]` (= all enabled), and
  // NEVER costs the checkbox its click.
  // -------------------------------------------------------------------------

  it("a_tool_the_user_unchecked_in_Settings_is_marked_on_its_checkbox", async () => {
    // `enabledTools: ["grep"]` — `read_file` is OFF app-wide, so a `tools:`
    // override naming it is a preference that cannot take effect. The row says
    // so, on the verb it applies to, and `grep` (which IS enabled) carries
    // nothing.
    openDialog({ enabledTools: ["grep"] });
    await screen.findByText("scout");
    expect(toolLabel("read_file").textContent).toContain(UNCHECKED_MARK);
    expect(toolLabel("grep").textContent).not.toContain(UNCHECKED_MARK);
    // And the mark exists ONCE — the whole cluster has one unchecked name in it,
    // so a mark that leaked onto every row or into the row's caption would be a
    // line nobody can attribute to a verb.
    expect(marks()).toHaveLength(1);
  });

  it("enabledTools_empty_marks_nothing ([] is the all-enabled convention)", async () => {
    // The trap this pins: a naive `!enabledTools.includes(name)` reads `[]` as
    // "everything unchecked" and marks the ENTIRE catalog — the opposite of what
    // the field means (`settings_types.rs`: `[]` = all tools enabled; the copy in
    // `GeneralSection` says "empty = all tools"). The normalisation to "null =
    // all" happens once, in the dialog.
    openDialog({ enabledTools: [] });
    await screen.findByText("scout");
    expect(marks()).toHaveLength(0);
    expect(toolLabel("read_file").textContent).not.toContain(UNCHECKED_MARK);
    expect(toolLabel("grep").textContent).not.toContain(UNCHECKED_MARK);
  });

  it("a marked checkbox is still tickable and still writes the override", async () => {
    // The mark is INFORMATION, never a control state. An override entry naming a
    // currently-unchecked verb is a real, storable preference — the user may turn
    // the verb back on in Settings tomorrow, and the entry they wrote today is
    // then live. So the checkbox stays tickable and the write still names the
    // tool. This is the pin that stops the "obvious" fix of adding `disabled` —
    // a state no checkbox in this repo has ever had.
    const { onPatch } = openDialog({ enabledTools: ["grep"] });
    await screen.findByText("scout");
    // First: the verb IS marked (otherwise this test proves nothing about a
    // marked control — it would pass on an unmarked one).
    expect(toolLabel("read_file").textContent).toContain(UNCHECKED_MARK);
    const box = screen.getByRole("checkbox", {
      name: "Override tool read_file for scout",
    }) as HTMLInputElement;
    expect(box.hasAttribute("disabled")).toBe(false);
    expect(box.disabled).toBe(false);
    fireEvent.click(box);
    // The write is the ordinary one: the tool name lands in the entry's list.
    // (The tick itself is not asserted — the checkbox is CONTROLLED by the
    // stored entry and this harness never re-renders with the write, so the DOM
    // box stays unticked here; `unticking_every_tool_…` is the render that
    // watches the ticked state move.)
    expect(onPatch).toHaveBeenCalledTimes(1);
    expect(onPatch.mock.calls[0][0]).toEqual({ scout: { tools: ["read_file"] } });
  });

  it("the mark does not disturb the layer columns or the inherit copy", async () => {
    // The mark sits in the CHECKBOX CLUSTER only. The three field lines'
    // ADR 0068 layer labels and ADR 0067's labelled empty state are Rust's
    // answer about a FETCH, and an app-wide tool filter says nothing about which
    // layer supplied a field — so the same row with a name unchecked still
    // reports `override` / `file` / `Inherits parent tools` exactly as before.
    openDialog({
      enabledTools: ["grep"],
      agentOverrides: { scout: { model: "tama/Qwen3.8" } },
      rows: [
        row({
          override: { model: "tama/Qwen3.8", thinking: null, tools: null, permission: null },
          file: { model: "openai/GPT-5", thinking: "low", tools: null, permission: null },
          effective: {
            model: "tama/Qwen3.8",
            thinking: "low",
            tools: null,
            permission: null,
          },
          source: {
            model: "override",
            thinking: "file",
            tools: "parent",
            permission: "parent",
          },
        }),
      ],
    });
    await screen.findByText("scout");
    const modelLine = screen.getByText("Model").closest("div")!;
    expect(within(modelLine as HTMLElement).getByText("override")).toBeTruthy();
    expect(screen.getByText("Inherits parent tools")).toBeTruthy();
    // The mark is present, and it is nowhere near those lines: it is inside the
    // read_file label and nowhere else.
    expect(marks()).toHaveLength(1);
    expect(marks()[0].closest("label")).toBe(toolLabel("read_file"));
  });

  it("a_definition_the_tool_gate_empties_shows_the_refusal_instead_of_runs", async () => {
    // (ADR 0126) The total-drop case. `effective.tools` is `[]` here, and the
    // ordinary caption would render that as `runs: —` — which reads as "inherits
    // the parent" and is a lie: the dispatch REFUSES. The stored entry is what
    // puts the row in the `runs:` branch at all — without one the row takes ADR
    // 0067's inherit copy (the test below) and the assertion on the absence of
    // `runs:` could not fail.
    openDialog({
      agentOverrides: { scout: { tools: ["grep"] } },
      rows: [row({ ...toolsColumns([]), toolsRefused: ["grep"] })],
    });
    await screen.findByText("scout");
    const line = toolsLine();
    expect(line.textContent).toContain(REFUSED_MARK);
    // And the lie it replaces is GONE — not appended to, which would leave the
    // row asserting both things at once.
    expect(line.textContent).not.toContain("runs:");
    // The `file:` column is still verbatim frontmatter: the gate removes a tool
    // from the DISPATCH, never from the record of what the file said.
    expect(line.textContent).toContain("file: grep");
  });

  it("a_refused_file_tools_list_replaces_the_inherit_copy_too", async () => {
    // The FILE rung with NO stored override — the modal's ordinary shape, and the
    // one the test above never reaches: that row reads `Inherits the file's
    // tools`, which promises the very launch the dispatch refuses. This is why
    // `AgentRow` decides the refusal BEFORE the `stored?.tools` branch.
    openDialog({ rows: [row({ ...toolsColumns(null), toolsRefused: ["grep"] })] });
    expect(await screen.findByText(REFUSED_MARK)).toBeTruthy();
    expect(screen.queryByText("Inherits the file's tools")).toBeNull();
  });

  it("toolsRefused_empty_renders_the_ordinary_runs_caption (the default install)", async () => {
    // The other half of the pin, and the one that keeps the refusal from being a
    // permanent caption: `[]` is Rust's "nothing refused" — every row of the
    // default install, where `enabledTools` is empty and the gate is a no-op.
    openDialog({
      agentOverrides: { scout: { tools: ["grep"] } },
      rows: [row({ ...toolsColumns(["grep"]), toolsRefused: [] })],
    });
    await screen.findByText("scout");
    expect(toolsLine().textContent).not.toContain(REFUSED_MARK);
    expect(toolsLine().textContent).toContain("runs: grep");
  });

  it("a_pinned_model_missing_from_the_catalog_renders_as_a_disabled_item", async () => {
    // The `staleOverride` rule: a pinned model no longer in the catalog matches
    // no item, so Radix would show the placeholder and misrepresent the saved
    // state. It becomes its own DISABLED item instead.
    openDialog({
      agentOverrides: { scout: { model: "gone/m1" } },
      rows: [
        row({
          override: { model: "gone/m1", thinking: null, tools: null, permission: null },
          effective: { model: "openai/GPT-5", thinking: null, tools: null, permission: null },
          source: { model: "override", thinking: "parent", tools: "parent", permission: "parent" },
        }),
      ],
    });
    const trigger = await screen.findByRole("button", {
      name: "Model for scout",
    });
    // The trigger shows the STORED value, not the placeholder.
    expect(trigger.textContent).toContain("gone/m1");
    expect(trigger.textContent).not.toContain("Inherits");
    fireEvent.click(trigger);
    const stale = innerDialog().querySelector("[aria-disabled=true]");
    expect(stale).toBeTruthy();
    expect(stale?.textContent).toContain("gone/m1");
  });

  // -------------------------------------------------------------------------
  // The selectability gate (issue #9, the subagent half). The session picker
  // greys out a model the harness cannot speak; this picker feeds a SUBAGENT,
  // so the SAME `selectable` flag has to reach it — otherwise the two surfaces
  // disagree about which models exist for the same user.
  // -------------------------------------------------------------------------
  it("an_unselectable_model_renders_disabled_with_its_reason_in_the_subagent_picker", async () => {
    // `selectable: false` + `supportsTools: false` is the engine's
    // `is_selectable()` saying "no tool support advertised" — the row must say
    // so, and clicking it must write NOTHING (a dispatch on it would fail).
    const { onPatch } = openDialog({
      models: [
        ...MODELS,
        {
          id: "reader",
          provider: "tama",
          contextWindow: 32_000,
          supportsThinking: false,
          thinkingLevels: [],
          supportsTools: false,
          selectable: false,
        },
      ],
    });
    fireEvent.click(
      await screen.findByRole("button", { name: "Model for scout" }),
    );
    const row = within(innerDialog())
      .getByText(/^reader/)
      .closest("[role=button]") as HTMLElement;
    expect(row.getAttribute("aria-disabled")).toBe("true");
    expect(row.textContent).toContain("no tool support advertised");
    // The provider cue survives the direct mapping (the same display name
    // `modelItemsFromCatalog` used to decorate with).
    expect(row.textContent).toContain("Tama");
    fireEvent.click(row);
    expect(onPatch).not.toHaveBeenCalled();
  });

  it("an_unselectable_model_on_the_wire_half_says_unsupported_wire", async () => {
    // The OTHER sentence of the same gate: `supportsTools: true` but the wire
    // api does not parse. Two halves, two strings — a user fixing a provider
    // needs to know WHICH half failed.
    openDialog({
      models: [
        ...MODELS,
        {
          id: "gemini",
          provider: "tama",
          contextWindow: 32_000,
          supportsThinking: false,
          thinkingLevels: [],
          supportsTools: true,
          selectable: false,
        },
      ],
    });
    fireEvent.click(
      await screen.findByRole("button", { name: "Model for scout" }),
    );
    const row = within(innerDialog())
      .getByText(/^gemini/)
      .closest("[role=button]") as HTMLElement;
    expect(row.getAttribute("aria-disabled")).toBe("true");
    expect(row.textContent).toContain("unsupported wire");
  });

  it("a_selectable_model_still_selects_for_a_subagent", async () => {
    // The guard is PER ROW, not a blanket disable — the whole point of carrying
    // `selectable` rather than filtering the list.
    const { onPatch } = openDialog();
    fireEvent.click(
      await screen.findByRole("button", { name: "Model for scout" }),
    );
    fireEvent.click(within(innerDialog()).getByText("Qwen3.8"));
    expect(onPatch).toHaveBeenCalledWith({ scout: { model: "tama/Qwen3.8" } });
  });

  it("the_thinking_select_offers_the_union_of_the_models_levels_plus_Inherits", async () => {
    openDialog();
    fireEvent.click(
      await screen.findByRole("combobox", { name: "Thinking for scout" }),
    );
    const options = await screen.findAllByRole("option");
    // FIRST-SEEN order across the models (the `thinkingLevelUnion` rule — not
    // lexicographic), with the `Inherits` row.
    expect(options.map((o) => o.textContent)).toEqual([
      "Inherits",
      "high",
      "medium",
      "low",
    ]);
  });

  it("a_stored_thinking_level_outside_the_union_renders_as_its_own_disabled_option", async () => {
    // The per-row analogue of `SettingsPage`'s `storedLevelOutsideUnion`: a
    // STORED level no model still advertises must render, or Radix shows the
    // placeholder and the row lies about the saved state. (The control keys on the
    // STORED value — the picker shows what was PINNED, which is not necessarily
    // what runs; the `runs` column carries the other half.)
    //
    // DISABLED, symmetric with the stale MODEL item: clicking an item whose value
    // the control already holds re-fires `onValueChange` with the same value and
    // rewrites the same level — a control that looks like it does something and
    // does a pointless save.
    //
    // The fixture is a state the resolver CAN produce: an override level the
    // winning model does not advertise is DEMOTED, and this one is advertised by
    // NO model at all, so nothing runs it and the source falls to the parent rung.
    openDialog({
      agentOverrides: { scout: { thinking: "max" } },
      rows: [
        row({
          override: { model: null, thinking: "max", tools: null, permission: null },
          effective: { model: null, thinking: null, tools: null, permission: null },
          source: { model: "parent", thinking: "parent", tools: "parent", permission: "parent" },
        }),
      ],
    });
    const trigger = await screen.findByRole("combobox", {
      name: "Thinking for scout",
    });
    expect(trigger.textContent).toContain("max");
    fireEvent.click(trigger);
    const stale = await screen.findByRole("option", { name: "max" });
    expect(stale.getAttribute("aria-disabled")).toBe("true");
  });

  it("a_demoted_thinking_level_still_shows_the_pin_and_the_runs_column_shows_the_demotion", async () => {
    // The state the resolver produces when a stored level is not one the winning
    // model advertises: the pin is NOT dropped and NOT reported as effective —
    // `effective.thinking` is `null` and `source.thinking` names the parent rung
    // (`commands::agents::tests::an_override_thinking_the_winning_model_lacks_is_
    // demoted` is the Rust half of this pair). The row therefore has to say BOTH
    // things at once: the picker still shows the pinned level (it shows what the
    // user saved), and the `runs` column says nothing runs it.
    //
    // `max` is outside EVERY model's advertised set here (the fixture's union is
    // `high`/`medium`/`low`), so the DISABLED stale item is what carries the pin in
    // the opened list — the same item the test above pins, doing the same job for a
    // level the winning model demoted. It is not decoration: drop `disabled` and the
    // assertion below fails, so this pair of columns disagreeing honestly is pinned
    // through a control that cannot re-commit the value.
    openDialog({
      agentOverrides: { scout: { model: "openai/GPT-5", thinking: "max" } },
      rows: [
        row({
          override: { model: "openai/GPT-5", thinking: "max", tools: null, permission: null },
          effective: { model: "openai/GPT-5", thinking: null, tools: null, permission: null },
          source: { model: "override", thinking: "parent", tools: "parent", permission: "parent" },
        }),
      ],
    });
    const trigger = await screen.findByRole("combobox", {
      name: "Thinking for scout",
    });
    // The pin is still visible (not silently dropped, not the placeholder)…
    expect(trigger.textContent).toContain("max");
    expect(trigger.textContent).not.toContain("Inherits");
    // …and it is not offered as a live choice the click could re-commit.
    fireEvent.click(trigger);
    expect(
      (await screen.findByRole("option", { name: "max" })).getAttribute(
        "aria-disabled",
      ),
    ).toBe("true");
    // The runs column tells the other half: nothing runs the pinned level.
    const thinkingLine = screen.getByText("Thinking").closest("div")!;
    expect(thinkingLine.textContent).toContain("runs —");
    expect(within(thinkingLine as HTMLElement).getByText("Inherits parent")).toBeTruthy();
  });

  it("the_search_filters_rows_by_case_insensitive_name_substring", async () => {
    openDialog({
      rows: [
        row(),
        row({ name: "planner", path: "/p/.agents/agents/planner.md" }),
      ],
    });
    await screen.findByText("planner");
    fireEvent.change(screen.getByPlaceholderText("Search agents…"), {
      target: { value: "PLAN" },
    });
    expect(screen.queryByText("scout")).toBeNull();
    expect(screen.getByText("planner")).toBeTruthy();
  });

  // -------------------------------------------------------------------------
  // The orphan rows — PORTED from the deleted `SettingsPage.test.tsx` with the
  // affordance itself (ADR 0023's AMENDED consequence: an orphaned override is
  // inert, and a remove button on its row is the ONLY cleanup path; this modal
  // is where that button lives now). The two the deletion notice named plus the
  // four sibling behaviours it took with them.
  // -------------------------------------------------------------------------

  it("an_orphaned_override_renders_with_a_remove_button", async () => {
    // PORTED. A stored key matching no discovered definition (its file was
    // removed or renamed): a muted row with a remove button, ADDITIONAL to the
    // discovered rows.
    const { onPatch } = openDialog({ agentOverrides: { ghost: { model: "p/m1" } } });
    expect(await screen.findByText("ghost")).toBeTruthy();
    expect(
      screen.getByText("No longer discovered (stale override)"),
    ).toBeTruthy();
    // The discovered agent is still listed (the orphan is ADDITIONAL).
    expect(screen.getByText("scout")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove ghost override" }));
    const next = onPatch.mock.calls[0][0] as AgentOverrides;
    expect("ghost" in next).toBe(false);
    expect(next).toEqual({});
  });

  it("a_case_variant_key_is_not_treated_as_an_orphan", async () => {
    // PORTED. The orphan filter matches through the ASCII fold, so a
    // hand-edited `"Ghost"` beside a discovered `ghost` IS that agent's stored
    // override — calling it stale would invite the user to delete a live
    // override.
    openDialog({
      rows: [row({ name: "ghost", path: "/u/.agents/agents/ghost.md" })],
      agentOverrides: { Ghost: { model: "tama/Qwen3.8" } },
    });
    expect(screen.queryByText("Ghost")).toBeNull();
    expect(
      screen.queryByText("No longer discovered (stale override)"),
    ).toBeNull();
    // And the row shows the stored value (the fold-matched lookup), not the
    // placeholder.
    const trigger = await screen.findByRole("button", {
      name: "Model for ghost",
    });
    expect(trigger.textContent).toContain("Qwen3.8");
    expect(trigger.textContent).not.toContain("Inherits");
  });

  it("a_stale_override_value_renders_as_its_own_option", async () => {
    // PORTED (the disabled-item half, alongside
    // `a_pinned_model_missing_from_the_catalog…`): a stored key the catalog no
    // longer resolves must show as its own DISABLED item — not fall back to the
    // placeholder — and clicking it saves NOTHING.
    const { onPatch } = openDialog({
      agentOverrides: { scout: { model: "gone/m1" } },
    });
    const trigger = await screen.findByRole("button", {
      name: "Model for scout",
    });
    fireEvent.click(trigger);
    const stale = innerDialog().querySelector("[aria-disabled=true]");
    expect(stale).toBeTruthy();
    expect(stale?.textContent).toContain("gone/m1");
    fireEvent.click(stale!);
    expect(onPatch).not.toHaveBeenCalled();
  });

  it("a_mixed_case_stored_override_renders_in_the_row", async () => {
    // PORTED. The backend resolves the map's keys case-insensitively
    // (`eq_ignore_ascii_case`), so a hand-edited `"Scout"` for `scout` IS the
    // stored override — an exact-case lookup would show the placeholder, a
    // false claim about the saved state.
    openDialog({
      agentOverrides: { Scout: { model: "gone/m1" } },
    });
    const trigger = await screen.findByRole("button", {
      name: "Model for scout",
    });
    expect(trigger.textContent).toContain("gone/m1");
    expect(trigger.textContent).not.toContain("Inherits");
    fireEvent.click(trigger);
    const stale = innerDialog().querySelector("[aria-disabled=true]");
    expect(stale?.textContent).toContain("gone/m1");
  });

  it("saving_drops_case_variant_twin_keys", async () => {
    // PORTED. `"Scout"` alongside `"scout"` (a pre-fix write can create one): a
    // save must leave EXACTLY ONE key — the canonical name — or the backend's
    // case-insensitive `.find` picks between twins in nondeterministic HashMap
    // order. The helper owns the rule (`agentOverrides.test.ts`); this pins that
    // the dialog routes through it rather than hand-spreading.
    const { onPatch } = openDialog({
      agentOverrides: { Scout: { model: "gone/m1" }, scout: { model: "p/m1" } },
    });
    fireEvent.click(await screen.findByRole("button", { name: "Model for scout" }));
    fireEvent.click(await screen.findByText("GPT-5"));
    const next = onPatch.mock.calls[0][0] as AgentOverrides;
    expect(Object.keys(next)).toEqual(["scout"]);
    expect("Scout" in next).toBe(false);
    expect(next.scout).toEqual({ model: "openai/GPT-5" });
  });

  it("a_non_ascii_case_variant_key_is_not_matched", async () => {
    // PORTED. The fold is ASCII-only, mirroring the backend: a hand-edited
    // `"É-claude"` does NOT match the discovered `é-claude`, so the row shows
    // the placeholder (a Unicode `toLowerCase()` fold would wrongly show the
    // stored value) and the key surfaces as an orphan — the only place its
    // remove button can be reached.
    openDialog({
      rows: [row({ name: "é-claude", path: "/u/.agents/agents/é-claude.md" })],
      agentOverrides: { "\u00C9-claude": { model: "tama/Qwen3.8" } },
    });
    const trigger = await screen.findByRole("button", {
      name: "Model for é-claude",
    });
    expect(trigger.textContent).toContain("Inherits");
    expect(await screen.findByText("\u00C9-claude")).toBeTruthy();
    expect(
      screen.getByText("No longer discovered (stale override)"),
    ).toBeTruthy();
  });

  it("noSpaceOpen offers NO remove button for an undiscovered key (the modal cannot prove it stale)", async () => {
    // The false-positive this pins. With no Space open the LIST above is the
    // user-level set only, so an override for a definition some PROJECT defines is
    // "undiscovered" here while being live in every project that defines it — and
    // this modal is ADR 0023's ONLY cleanup path, so a working trash button on that
    // row invites deleting data that is not stale. The modal cannot know whether a
    // name is discovered in SOME project, so it does not offer the removal at all.
    const { onPatch } = openDialog({
      noSpaceOpen: true,
      rows: [row({ scope: "user", path: "/u/.agents/agents/scout.md" })],
      agentOverrides: { ghost: { model: "p/m1" } },
    });
    // The stored map still drives the discovered row (nothing about editing broke).
    expect(await screen.findByText("scout")).toBeTruthy();
    // The orphan row is not offered: no "stale override" claim, and crucially no
    // destructive control aimed at a key the modal cannot prove stale.
    expect(
      screen.queryByText("No longer discovered (stale override)"),
    ).toBeNull();
    expect(screen.queryByText("ghost")).toBeNull();
    expect(
      screen.queryByRole("button", { name: "Remove ghost override" }),
    ).toBeNull();
    // …and nothing can be written from the block that would have removed it.
    expect(onPatch).not.toHaveBeenCalled();
  });

  it("a Space open still offers the remove button for an orphan", async () => {
    // The other half of the trade-off: with a Space the discovery is the real
    // catalog for that `cwd`, so "not discovered" means what the label says and the
    // removal stays available. Pinning this keeps the fix above from being widened
    // into deleting ADR 0023's cleanup path.
    const { onPatch } = openDialog({
      noSpaceOpen: false,
      agentOverrides: { ghost: { model: "p/m1" } },
    });
    expect(
      await screen.findByRole("button", { name: "Remove ghost override" }),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Remove ghost override" }));
    expect(onPatch.mock.calls[0][0]).toEqual({});
  });

  // -------------------------------------------------------------------------
  // The stored-pin disagreement cue (`row.override` vs the store-side map).
  // -------------------------------------------------------------------------

  it("a row whose stored pin differs from the picker says so and names the wire value", async () => {
    // `row.override` is the stored entry as the BACKEND's selector read it; the
    // picker is bound to the live settings document, which the dialog looks up
    // through its own fold scan. The two selectors can land on different entries —
    // the hand-edited case-fold twin is the shipped case (Rust picks between
    // `"Scout"` and `scout` by HashMap order, the picker takes the first key in
    // document order) — and a Rust-side write can also beat the store's last read.
    // The row then shows one pin while the dispatch resolves the other, so the
    // difference gets a line of plain text naming what the backend sees.
    openDialog({
      agentOverrides: { scout: { model: "tama/Qwen3.8" } },
      rows: [
        row({
          override: { model: "openai/GPT-5", thinking: null, tools: null, permission: null },
          effective: { model: "openai/GPT-5", thinking: null, tools: null, permission: null },
          source: { model: "override", thinking: "parent", tools: "parent", permission: "parent" },
        }),
      ],
    });
    const cue = await screen.findByText(/stored pin the last fetch saw differs/);
    // It NAMES the value, or it would be a warning the user cannot act on.
    expect(cue.textContent).toContain("openai/GPT-5");
    // And it names WHICH field, because three fields can disagree independently.
    expect(cue.textContent).toContain("model");
    // Plain text, not a control (the shadowing report's rule — nothing here is
    // clickable, and the user resolves it by editing the picker).
    expect(cue.closest('[role="button"]')).toBeNull();
  });

  it("a row whose stored pin matches the picker shows no disagreement cue", async () => {
    // The ordinary case, pinned so the cue cannot degrade into a line every row
    // carries: the wire column and the store-side entry agree, so there is nothing
    // to warn about.
    openDialog({
      agentOverrides: { scout: { model: "tama/Qwen3.8", thinking: "high" } },
      rows: [
        row({
          override: { model: "tama/Qwen3.8", thinking: "high", tools: null, permission: null },
          effective: { model: "tama/Qwen3.8", thinking: "high", tools: null, permission: null },
          source: { model: "override", thinking: "override", tools: "parent", permission: "parent" },
        }),
      ],
    });
    await screen.findByText("scout");
    expect(screen.queryByText(/differs/)).toBeNull();
  });

  it("a pin the user just changed in this modal raises no disagreement cue", async () => {
    // The cue's one false positive, pinned away. `row.override` is a FETCH-time
    // value (the same lag the `runs` columns carry), so the moment the user picks a
    // different model the wire column differs from the store-side map ON PURPOSE.
    // Calling that "the pin the last fetch saw differs" would be a lie — the save is
    // in flight, and the backend already has the new value. The disagreement worth
    // naming is the one this dialog did not cause: two selectors reading one map
    // differently (the case-fold twin), or a file something else wrote (and the
    // failed-save case, which the harness here cannot show because it never fails a
    // write — `SpacesList.test.tsx`'s `a failed save re-arms the stored-pin cue…`
    // covers that direction).
    //
    // Rendered through `renderControlled`, because the false positive needs the
    // write to land in the document the dialog is handed while the rows stay the
    // ones the mount fetched — exactly the live shape.
    renderControlled({
      rows: [
        row({
          override: { model: "openai/GPT-5", thinking: null, tools: null, permission: null },
          effective: { model: "openai/GPT-5", thinking: null, tools: null, permission: null },
          source: { model: "override", thinking: "parent", tools: "parent", permission: "parent" },
        }),
      ],
      agentOverrides: { scout: { model: "openai/GPT-5" } },
    });
    // Before the edit the two agree, so there is no cue to begin with…
    expect(screen.queryByText(/differs/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Model for scout" }));
    fireEvent.click(within(innerDialog()).getByText("Qwen3.8"));
    // The picker now shows the new pin (the write landed in the harness's copy).
    expect(
      screen.getByRole("button", { name: "Model for scout" }).textContent,
    ).toContain("Qwen3.8");
    // …and the edit does not manufacture one.
    expect(screen.queryByText(/differs/)).toBeNull();
  });

  // -------------------------------------------------------------------------
  // The shadowing report (ADR 0065 — disclosed, never listed).
  // -------------------------------------------------------------------------
  it("a_shadowed_row_reports_the_loser_as_text_and_never_as_a_control", async () => {
    openDialog({ rows: [row({ shadowed: [shadow()] })] });
    const path = await screen.findByText("/u/.pi/agent/agents/scout.md");
    // The loser's name and path are READABLE…
    expect(path.parentElement?.textContent).toContain("scout");
    // …and the winner stays the ONLY row for that name, so the loser is never a
    // control: `queryByRole("button", …)` is the absence assertion ADR 0065 asks
    // for (a row for a loser is a control that names a definition resolving to
    // the WINNER's file).
    expect(screen.queryByRole("button", { name: "scout" })).toBeNull();
    expect(path.closest('[role="button"]')).toBeNull();
    expect(path.getAttribute("tabindex")).toBeNull();
    // The clause names the WINNER's scope (the cause), not the loser's: two
    // roots per level and two user roots mean a `user` loser can lose to a
    // `user` winner, so wording keyed on the loser is false in shipped
    // configurations.
    expect(
      screen.getByText("1 agent is shadowed by a space agent with the same name"),
    ).toBeTruthy();
  });

  it("a_shadow_report_under_a_global_winner_says_global", async () => {
    openDialog({
      rows: [
        row({
          scope: "user",
          path: "/u/.agents/agents/scout.md",
          shadowed: [shadow({ path: "/u/.pi/agent/agents/scout.md" })],
        }),
      ],
    });
    expect(
      await screen.findByText(
        "1 agent is shadowed by a global agent with the same name",
      ),
    ).toBeTruthy();
  });

  it("the_search_needle_filters_the_shadow_report_with_the_rows", async () => {
    // The block can never contradict the list above it: filter the losers by
    // the SAME needle the rows use.
    openDialog({
      rows: [
        row({ shadowed: [shadow()] }),
        row({
          name: "planner",
          path: "/p/.agents/agents/planner.md",
          shadowed: [
            shadow({ name: "planner", path: "/u/.pi/agent/agents/planner.md" }),
          ],
        }),
      ],
    });
    await screen.findByText("/u/.pi/agent/agents/planner.md");
    fireEvent.change(screen.getByPlaceholderText("Search agents…"), {
      target: { value: "scout" },
    });
    expect(screen.queryByText("/u/.pi/agent/agents/planner.md")).toBeNull();
    expect(screen.getByText("/u/.pi/agent/agents/scout.md")).toBeTruthy();
  });

  it("noSpaceOpen_states_the_rows_are_the_global_set_and_leaves_everything_editable", async () => {
    // The override map is GLOBAL, so with no Space there is still exactly one
    // correct thing to write: the rows are the user-level set (what the deleted
    // Settings section offered). This flag changes the COPY only — a disabled
    // control would imply the settings are read-only, and they are not.
    openDialog({
      noSpaceOpen: true,
      rows: [row({ scope: "user", path: "/u/.agents/agents/scout.md" })],
    });
    expect(
      await screen.findByText(
        "No Space open — showing your global Agent definitions",
      ),
    ).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Model for scout" }).hasAttribute(
        "disabled",
      ),
    ).toBe(false);
    expect(
      screen.getByRole("checkbox", {
        name: "Override tool read_file for scout",
      }).hasAttribute("disabled"),
    ).toBe(false);
  });

  // -------------------------------------------------------------------------
  // The declared `permission:` block (issue #101 part (c)) — DISPLAY ONLY.
  //
  // Every fixture below is built through `block` / `rules` / `rule` / `toolWide`
  // / `note`, which construct the WIRE shapes Rust actually emits (re-derived
  // from `definition_permission.rs` + `commands/agents.rs`, not from the plan):
  // `tools` is an ORDERED ARRAY OF PAIRS, `whole_tool` is snake_case, and a note
  // is one object keyed by its camelCase variant. A type that drifted from the
  // Rust serde shape would not compile here.
  // -------------------------------------------------------------------------

  it("a_row_renders_the_definitions_declared_permission_block", async () => {
    // A multi-tool block: `edit` with an ordered pattern map, then a bare-verdict
    // `bash`. The tool names and their verdicts must be readable, because the
    // whole point of #101 is that a declared block used to be silently ignored.
    openDialog({
      rows: [
        row({
          filePermission: block([
            ["edit", rules([rule("*", "deny"), rule("*.md", "allow")])],
            ["bash", toolWide("deny")],
          ]),
          source: {
            model: "parent",
            thinking: "parent",
            tools: "parent",
            permission: "file",
          },
        }),
      ],
    });
    const report = await permissionReport();
    expect(permissionLines(report)).toEqual([
      "edit * → deny",
      "edit *.md → allow",
      "bash → deny",
    ]);
    // THE `whole_tool` DISTINCTION, which is the only reason the field exists:
    // Rust stores a bare `bash: deny` as the catch-all `"*"` row PLUS the flag,
    // and an explicit `{"*": deny}` map as the same row WITHOUT it. The row says
    // "the file said tool-wide", so it must NOT print the stored `"*"` — a line
    // reading `bash * → deny` would report a pattern the file never wrote.
    expect(permissionLines(report)[2]).not.toContain("*");
    // And ADR 0068's layer vocabulary is REUSED, not re-invented: the block
    // carries the same `file` tag the three field lines use.
    expect(within(report).getByText("file")).toBeTruthy();
  });

  it("the_permission_display_preserves_file_order_and_never_sorts", async () => {
    // opencode resolves a tool's pattern object IN ORDER and the LAST matching
    // rule governs, so a sorted display would misrepresent which rule actually
    // decides — the same silent-no-op class #101 exists to fix.
    //
    // The fixture breaks BOTH plausible sort keys at once: the patterns are NOT
    // in lexicographic order (`src/lib/*.ts` sits BEFORE `src/generated/*`, which
    // sorts earlier), and the actions alternate deny/allow/deny/allow, which no
    // action sort can produce. A `.sort()` on either key — or on the tool names —
    // reorders this sequence, so this test can only stay green by not sorting.
    const scrambled = [
      rule("*", "deny"),
      rule("*.md", "allow"),
      rule("src/lib/*.ts", "deny"),
      rule("src/generated/*", "allow"),
    ];
    openDialog({
      rows: [
        row({
          filePermission: block([
            ["read", rules([rule("docs/**", "allow")])],
            ["edit", rules(scrambled)],
            ["bash", toolWide("ask")],
          ]),
          source: {
            model: "parent",
            thinking: "parent",
            tools: "parent",
            permission: "file",
          },
        }),
      ],
    });
    const report = await permissionReport();
    // ORDERED, as ONE sequence — never per-text `getByText`, which cannot
    // observe order. `read` before `edit` before `bash` is the file order (a
    // tool-name sort would put `bash` first); the four `edit` rows stay in the
    // scrambled order they arrived in.
    expect(permissionLines(report)).toEqual([
      "read docs/** → allow",
      "edit * → deny",
      "edit *.md → allow",
      "edit src/lib/*.ts → deny",
      "edit src/generated/* → allow",
      "bash → ask",
    ]);
  });

  it("a_row_with_no_permission_block_renders_no_permission_line", async () => {
    // The ordinary case stays lean, exactly like `ShadowReport` returning `null`
    // for zero losers: a file that says nothing about permissions has nothing to
    // disclose. `filePermission: null` + `frontmatterNotes: []` is what Rust
    // sends for such a file, and it is the fixture builder's DEFAULT — so this
    // also pins that the default row cannot start carrying a line on every row.
    openDialog();
    await screen.findByText("scout");
    expect(document.querySelector("[data-permission-report]")).toBeNull();
    expect(screen.queryByText("Permission")).toBeNull();
  });

  it("the_permission_block_is_plain_text_never_a_control", async () => {
    // Display-only scope, pinned the way the shadow report pins its own: the
    // block is the DEFINITION FILE's declaration, and there is no honest control
    // for it here (the rules are authored in the markdown file, never in this
    // modal). A control would promise an edit this component cannot perform.
    openDialog({
      rows: [
        row({
          filePermission: block([
            ["edit", rules([rule("*.md", "allow")])],
            ["bash", toolWide("deny")],
          ]),
          frontmatterNotes: [note("unrecognizedToolKey", "glob")],
          source: {
            model: "parent",
            thinking: "parent",
            tools: "parent",
            permission: "file",
          },
        }),
      ],
    });
    const report = await permissionReport();
    expect(report.closest('[role="button"]')).toBeNull();
    expect(report.getAttribute("tabindex")).toBeNull();
    // No control of ANY shape inside the block — not for the rules, not for the
    // notes.
    expect(report.querySelector("input")).toBeNull();
    expect(report.querySelector("button")).toBeNull();
    expect(report.querySelector('[role="button"]')).toBeNull();
    expect(report.querySelector('[role="combobox"]')).toBeNull();
    // And the row gained no new `onPatch` route: the dialog was opened with a
    // fresh spy and nothing has been written.
  });

  it("unrecognised_and_unsupported_rows_are_named_not_dropped", async () => {
    // The ANNOUNCE half of #101: a note is a report, never an error, and it must
    // NAME what the file said. Each fixture note is the serialised wire element
    // (`{"unrecognizedToolKey":"glob"}` and friends) — so a renamed field cannot
    // pass this test, because the renderer reads the tagged key.
    //
    // And the block carries its OWN unrecognised shape: a `ToolKey::Unrecognized`
    // is the externally-tagged OBJECT `{"unrecognized":"glob"}` (the tuple
    // element is an enum, so serde wraps it), not the bare string the eleven
    // recognised keys arrive as. It stays in the block — never dropped — so the
    // row names it too.
    //
    // ALL THREE `UnsupportedReason` variants ride here, because the union is a
    // mirror of the Rust enum and this file is the only place either side's
    // drift is visible: `bashPatternRules` (patterns over command text),
    // `pathPatternRules` (a pattern map on a path-taking tool) and
    // `nonPathToolPatternRules` (a pattern map on a tool with no path parameter
    // at all — ADR 0144) are DIFFERENT sentences on the wire and must not
    // collapse into one generic line.
    openDialog({
      rows: [
        row({
          // A note without a block is reachable: a `permission:` line that
          // yielded nothing readable at all is `filePermission: null` plus
          // `{"unknownKey":"permission"}`.
          filePermission: block([
            [{ unrecognized: "glob" }, rules([rule("*.json", "deny")])],
          ]),
          frontmatterNotes: [
            note("unknownKey", "temperature"),
            note("unrecognizedToolKey", "glob"),
            note("unsupportedUnvalidatedMatcher", "bashPatternRules"),
            note("unsupportedUnvalidatedMatcher", "pathPatternRules"),
            note("unsupportedUnvalidatedMatcher", "nonPathToolPatternRules"),
            note("unknownAction", "maybe"),
          ],
          source: {
            model: "parent",
            thinking: "parent",
            tools: "parent",
            permission: "file",
          },
        }),
      ],
    });
    const report = await permissionReport();
    // The unrecognised TOOL keeps its verbatim name (the silent-drop class #101
    // exists to fix has no path through the display either).
    expect(permissionLines(report)).toEqual(["glob *.json → deny"]);
    // Each note is its own line, naming BOTH the kind and the verbatim value.
    expect(
      within(report).getByText("unknown key: temperature"),
    ).toBeTruthy();
    expect(
      within(report).getByText("unrecognised tool key: glob"),
    ).toBeTruthy();
    expect(
      within(report).getByText(/bash pattern rules are parsed but NOT enforced/),
    ).toBeTruthy();
    // The path-pattern sibling of the same reason enum (issue #78's path-pattern
    // rows): parsed and ANNOUNCED, never enforced — the gate answers `AsSelf` for
    // a per-pattern ruleset. The generic `unsupported matcher: …` fall-through
    // would render the raw wire token here, which is not a sentence a user can
    // act on, so this variant gets its own arm.
    expect(
      within(report).getByText(/path pattern rules are parsed but NOT enforced/),
    ).toBeTruthy();
    // The third arm rides the ordered `toEqual` below alone. `/pattern rules …/`
    // is a SUBSTRING of the path arm's sentence, so a `getByText` on it cannot
    // tell the three apart — and the `toEqual` compares a SIX-entry array of
    // rendered `<p>` texts, not "one line or two": a wrong arm, a dropped row, or
    // a duplicated one all show up as a six-entry mismatch, so only the array can
    // tell.
    expect(within(report).getByText("unknown action: maybe")).toBeTruthy();
    // In FILE ORDER, one line per note — the Rust `Vec` order, nothing grouped
    // or deduped.
    expect(
      Array.from(report.querySelectorAll("p")).map((p) => p.textContent),
    ).toEqual([
      "unknown key: temperature",
      "unrecognised tool key: glob",
      "bash pattern rules are parsed but NOT enforced",
      "path pattern rules are parsed but NOT enforced",
      "pattern rules are parsed but NOT enforced — this tool takes no path",
      "unknown action: maybe",
    ]);
  });

  it("an_empty_notes_array_renders_nothing_extra", async () => {
    // `frontmatterNotes` is REQUIRED on the wire and arrives as `[]` for a clean
    // file (the `shadowed` precedent). An empty report must not become a line
    // every row carries.
    openDialog({
      rows: [
        row({
          filePermission: block([["bash", toolWide("deny")]]),
          frontmatterNotes: [],
          source: {
            model: "parent",
            thinking: "parent",
            tools: "parent",
            permission: "file",
          },
        }),
      ],
    });
    const report = await permissionReport();
    expect(permissionLines(report)).toEqual(["bash → deny"]);
    expect(report.querySelectorAll("p")).toHaveLength(0);
  });

  it("the_permission_block_reports_the_layer_rust_named", async () => {
    // The block prints the layer the RESOLVER reported (`source.permission`),
    // not one this component guesses. Rust says `file` exactly when the block
    // exists, so the honest rendering is Rust's word — and a row whose notes
    // announce a block that never parsed carries `parent`, which reads through
    // the SAME ADR 0068 rung as the three field lines.
    openDialog({
      rows: [
        row({
          filePermission: block([["edit", rules([rule("*", "deny")])]]),
          source: {
            model: "parent",
            thinking: "parent",
            tools: "parent",
            permission: "file",
          },
        }),
      ],
    });
    const report = await permissionReport();
    expect(within(report).getByText("file")).toBeTruthy();
    expect(within(report).queryByText("override")).toBeNull();
  });
});

// ═══════════════════════════════════════════════════════════════════════════
// The permission-block query helpers (see the `#101 part (c)` block above).
// ═══════════════════════════════════════════════════════════════════════════

/** The permission block's container. `data-permission-report` is the ordered
 *  hook the order test needs — `ShadowReport` gets away with a bare text query
 *  because its loser paths are unique strings, but a rule line like `* → deny`
 *  is not, and an ORDERED node list has to start from the block itself. The
 *  `data-*` hook is this repo's idiom for exactly that (`data-reasoning-content`
 *  in `Reasoning.tsx`, `data-changes-group-row` in `ChangesGroupCard.tsx`). */
async function permissionReport(): Promise<HTMLElement> {
  // The dialog renders synchronously; the await is the same settle `findBy*`
  // gives every other test in this file, so a missing block fails LOUDLY rather
  // than vacuously.
  await screen.findByText("scout");
  const report = document.querySelector("[data-permission-report]");
  if (report === null) throw new Error("no [data-permission-report] rendered");
  return report as HTMLElement;
}

/** The block's rule lines, IN DOM ORDER, each reconstructed from its own child
 *  spans (`["edit", "*.md", "→ allow"]` → `"edit *.md → allow"`). One joined
 *  ORDERED array is what makes the no-sort test able to FAIL: an array
 *  comparison catches a reorder, where `getByText("*.md")` cannot. */
function permissionLines(report: HTMLElement): string[] {
  return Array.from(report.querySelectorAll("[data-permission-rule]")).map(
    (line) =>
      Array.from(line.children)
        .map((part) => part.textContent ?? "")
        .join(" "),
  );
}

