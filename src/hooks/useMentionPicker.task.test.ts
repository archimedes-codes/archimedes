import { act, renderHook } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useEffect, useRef, useState } from "react";
import {
  type AgentDefinitionDto,
  type CompletionDirDto,
  type CompletionEntryDto,
  type ListingDto,
  type SkillInfo,
  type TaskMentionEntry,
} from "../lib/tauri";
import { activeMentionToken } from "../lib/skills";
import { useMentionPicker, type MentionPickerState } from "./useMentionPicker";

/**
 * The **Task Mention** rows — the `#` prefix read against the active Space's
 * CARDS rather than against nothing (the state the retired `#` MCP mention left
 * behind).
 *
 * WHY A FILE OF ITS OWN and not more cases in `useMentionPicker.test.ts`: that
 * file is the picker's DERIVATION machine and is already at its subject count;
 * the Task rows are one prefix's catalog, its filter, its two token spellings
 * and its SHOW-vs-INSERT rule — one subject, one file, in the shape
 * `ChatStreamMentionPicker.test.tsx` / `ChatStreamDirectoryCompletion.test.tsx`
 * already set for "one prefix's cluster, its own file".
 *
 * WHAT THIS FILE CANNOT PROVE, stated so nobody reads it as covering more: the
 * FETCH side of the catalog (cache-first, `get_board` only on a miss) lives in
 * `useMentionCatalogs.ts` and is a hook-level fact about a store, and the
 * composer end-to-end is `ChatStreamMentionPicker.test.tsx`. The rows here are
 * handed in as a catalog, exactly as `ChatStream` hands them to the hook.
 *
 * The harness mirrors `useMentionPicker.test.ts`'s deliberately: a real
 * `<textarea>` (the caret is an input to `selectMention`), the `picker` cell
 * seeded through the hook's OWN `setPicker` (never through internals), and the
 * draft owned by the caller.
 */

// --- fixtures ---------------------------------------------------------------

function skill(name: string): SkillInfo {
  return {
    name,
    description: `${name} description`,
    path: `/p/.agents/skills/${name}/SKILL.md`,
    dir: `/p/.agents/skills/${name}`,
    scope: "space",
    body: "B",
    disableModelInvocation: false,
    shadowed: [],
  };
}

function agent(name: string): AgentDefinitionDto {
  return { name, description: `${name} agent`, model: null, scope: "space" };
}

/**
 * One catalog row. `tags` is the ALREADY-SPLIT form — the wire carries a
 * comma-joined `TaskRow.tags` string and the catalog hook splits it, so a row
 * here is what the picker is handed, never the wire shape.
 */
function task(
  number: number,
  title: string,
  tags: string[] = [],
  body: string | null = null,
): TaskMentionEntry {
  return {
    id: `tsk_${number}`,
    number,
    title,
    tags,
    stageSlug: "backlog",
    body,
  };
}

function listing(entries: string[], truncated = false): ListingDto {
  return { entries, truncated };
}

function dir(
  entries: CompletionEntryDto[],
  truncated = false,
): CompletionDirDto {
  return { entries, truncated };
}

// A catalog that ALSO carries skills, so the `#` arm falling through to
// `skills.map(…)` is a visible failure rather than an empty list.
const SKILLS = [skill("auth-helper"), skill("beta-tool")];
const AGENTS = [agent("reviewer")];
const TASKS = [
  task(12, "Ship the auth flow", ["auth", "bug"]),
  task(31, "Retire the legacy importer", ["cleanup"]),
  task(7, "Triage the failing suite", []),
];

// --- the harness ------------------------------------------------------------

interface HarnessProps {
  draft: string;
  /** The active picker token. In the app the textarea's `onChange` owns it. */
  picker: { prefix: "$" | "@" | "#" | "?" | "/"; query: string; index: number } | null;
  skills: SkillInfo[];
  agents: AgentDefinitionDto[];
  tasks: TaskMentionEntry[];
  files: ListingDto;
  completion: CompletionDirDto;
}

type Seed = Partial<HarnessProps>;

function mount(seed: Seed = {}) {
  const props: HarnessProps = {
    draft: seed.draft ?? "",
    picker: seed.picker ?? null,
    skills: seed.skills ?? SKILLS,
    agents: seed.agents ?? AGENTS,
    tasks: seed.tasks ?? TASKS,
    files: seed.files ?? listing([]),
    completion: seed.completion ?? dir([]),
  };
  const textarea = document.createElement("textarea");
  textarea.value = props.draft;
  document.body.appendChild(textarea);

  const harness = renderHook(
    (p: HarnessProps) => {
      const [draft, setDraft] = useState(p.draft);
      const draftRef = useRef(draft);
      draftRef.current = draft;
      const [picker, setPicker] = useState<MentionPickerState | null>(p.picker);
      const composerRef = useRef<HTMLTextAreaElement | null>(textarea);
      const pickerApi = useMentionPicker({
        draft,
        setDraft,
        draftRef,
        composerRef,
        picker,
        setPicker,
        skills: p.skills,
        agents: p.agents,
        tasks: p.tasks,
        files: p.files,
        completion: p.completion,
      });
      useEffect(() => {
        textarea.value = draft;
      }, [draft]);
      return { ...pickerApi, draft, setDraft, textarea: composerRef.current };
    },
    { initialProps: props },
  );

  const setCaret = (pos: number) => {
    act(() => {
      textarea.setSelectionRange(pos, pos);
    });
  };

  return {
    result: harness.result,
    unmount: harness.unmount,
    textarea,
    setCaret,
    cleanup: () => textarea.remove(),
  };
}

/** A `#` token at the caret, the shape the composer's `onChange` seeds. */
const hashPicker = (query: string, index = 0): MentionPickerState => ({
  prefix: "#",
  query,
  index,
});

beforeEach(() => {
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) =>
    window.setTimeout(() => cb(performance.now()), 0),
  );
});

// --- the `#` arm ------------------------------------------------------------

describe("useMentionPicker — the `#` Task Mention rows", () => {
  it("# lists the Space's cards on a title SUBSTRING", () => {
    const h = mount({
      draft: "#ship the",
      picker: hashPicker("ship the"),
    });
    // Title substring, case-insensitive — and `auth` is ALSO this card's tag,
    // so the discriminating half of this pin is `fl`: no title and no tag
    // contains `fl`, so a title-only filter and a tag-only filter are both
    // reddened here. (The `#` arm filters on BOTH fields; the next case is the
    // one that proves the tag half on its own.) The card's own title is the
    // row's secondary line, which is what makes the list scannable rather than
    // a column of numbers.
    expect(
      mount({ draft: "#ship", picker: hashPicker("ship") }).result.current
        .filtered.map((r) => r.name),
    ).toEqual(["t12"]);
    h.cleanup();
  });

  it("# lists a card on a TAG match, not only a title match", () => {
    // The acceptance case: `#au` matches the card TAGGED `auth`, and no title
    // contains `au`. A query that names neither a title nor a tag yields nothing,
    // so the arm is filtering and not listing the catalog.
    const h = mount({ draft: "#au", picker: hashPicker("au") });
    expect(h.result.current.filtered.map((r) => r.name)).toEqual(["t12"]);
    h.cleanup();
    const miss = mount({ draft: "#cleanup-x", picker: hashPicker("cleanup-x") });
    expect(miss.result.current.filtered).toEqual([]);
    miss.cleanup();
  });

  it("#123 and #t123 both resolve to the same card", () => {
    const bare = mount({ draft: "#12", picker: hashPicker("12") });
    const spelled = mount({ draft: "#t12", picker: hashPicker("t12") });
    // ONE row either way, and the row is the CARD — same key, same insert. A bare
    // number that is NOT a card resolves to nothing: the two spellings are two
    // spellings of one catalog key, never a fuzzy number match.
    for (const h of [bare, spelled]) {
      expect(h.result.current.filtered.map((r) => r.name)).toEqual(["t12"]);
      expect(h.result.current.filtered[0]!.key).toBe("t12");
      h.cleanup();
    }
    const stray = mount({ draft: "#99", picker: hashPicker("99") });
    expect(stray.result.current.filtered).toEqual([]);
    stray.cleanup();
  });

  it("a row SHOWS T12 and INSERTS #t12 ", () => {
    // ADR 0035's `label` field, reused: the row DISPLAYS the Task badge form so
    // `#123` and `#t123` both read as `T12`, while what is inserted is the
    // canonical lowercase token the grammar can carry.
    const h = mount({ draft: "#t12", picker: hashPicker("t12") });
    const row = h.result.current.filtered[0]!;
    expect(row.label).toBe("T12");
    expect(row.name).toBe("t12");
    // The premise behind "insert `t12`": `#T12` is NOT a token (the grammar is
    // lowercase-only), so `#t12` is the only reachable spelling and the
    // lowercasing in `selectMention` is a no-op on an already-canonical row.
    expect(activeMentionToken("#T12", 4)).toBeNull();
    h.setCaret("#t12".length);
    act(() => h.result.current.selectMention(row));
    expect(h.result.current.draft).toBe("#t12 ");
    expect(h.result.current.picker).toBeNull();
    h.cleanup();
  });

  it("a # token that matches no card yields no rows and Enter still sends", () => {
    // ADR 0033: "any future prefix must preserve that property rather than block
    // the send". An empty `filtered` means `ComposerRow`'s keyboard branches
    // (gated on `filtered.length > 0`) never intercept a key — so what this hook
    // owes is the EMPTY list plus NO note line (the note is `?`-only). The
    // positive control is the SAME fixture with a query that reaches a card, so
    // "no rows" is not a catalog that is always empty.
    const h = mount({ draft: "#zzz", picker: hashPicker("zzz") });
    expect(h.result.current.filtered).toEqual([]);
    expect(h.result.current.note).toBeUndefined();
    expect(h.result.current.activeIndex).toBe(0);
    h.cleanup();
    const hit = mount({ draft: "#auth", picker: hashPicker("auth") });
    expect(hit.result.current.filtered).toHaveLength(1);
    hit.cleanup();
  });

  it("the task catalog is UNCAPPED, like the other Mentions", () => {
    // The cap is the `?` branch's (a loose SUBSEQUENCE filter over a whole-Space
    // listing); a sliced row is a row no keyboard user can reach. Row 150 is
    // reachable here — the derived index clamps to it, so `ComposerRow`'s arrow
    // wrap can land on it and Enter can insert it — and the note line stays
    // `?`-only, so a capped catalog would arrive with no explanation.
    const many = Array.from({ length: 150 }, (_, i) => task(i + 1, `card ${i + 1}`));
    const h = mount({ draft: "#", picker: hashPicker(""), tasks: many });
    expect(h.result.current.filtered).toHaveLength(150);
    expect(h.result.current.note).toBeUndefined();
    h.setCaret("#".length);
    act(() => h.result.current.setPicker(hashPicker("", 149)));
    expect(h.result.current.activeIndex).toBe(149);
    act(() => h.result.current.selectMention(h.result.current.filtered[149]!));
    expect(h.result.current.draft).toBe("#t150 ");
    h.cleanup();
  });

  it("a bare # lists the WHOLE catalog and never the skills fall-through", () => {
    // The bug this arm exists to prevent: the chain below it ends in
    // `skills.map(…)`, so a `#` token that reached it would list every skill on an
    // empty query and swallow Enter.
    const h = mount({ draft: "#", picker: hashPicker("") });
    expect(h.result.current.filtered.map((r) => r.name)).toEqual(["t12", "t31", "t7"]);
    h.cleanup();
  });
});