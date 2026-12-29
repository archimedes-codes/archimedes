import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import SidePane from "./SidePane";
import { useSubagents } from "../store/subagents";
import { useInteractive } from "../store/interactive";
import { useSessions } from "../store/sessions";
import { usePermissions } from "../store/permissions";
import { loadHistory } from "../lib/tauri";

// Mock the Tauri IPC layer; everything else (stores) is the real code.
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    respondInteractiveRequest: vi.fn().mockResolvedValue(undefined),
    respondPermission: vi.fn().mockResolvedValue(undefined),
    loadHistory: vi
      .fn()
      .mockResolvedValue({ rows: [], hasMore: false, todos: null }),
  };
});

beforeAll(() => {
  // jsdom has no pointer capture: stub it (the component guards the ELEMENT
  // with `?.`, not the method).
  if (!HTMLElement.prototype.setPointerCapture) {
    HTMLElement.prototype.setPointerCapture = vi.fn();
    HTMLElement.prototype.releasePointerCapture = vi.fn();
  }
});

beforeEach(() => {
  localStorage.clear();
  for (const id of Object.keys(useSubagents.getState().entries)) {
    useSubagents.getState().dismiss(id);
  }
  usePermissions.getState().dismissSessionPrompts("sub1");
  usePermissions.getState().dismissSessionPrompts("main1");
  useInteractive.getState().dismissSession("sub1");
  useInteractive.getState().dismissSession("main1");
  // A SECOND session (`main2`) and its own child (`sub2`): left seeded they
  // would change the board set the NEXT case derives. No case here seeds them
  // any more — the session-switch cases that did are gone with the auto-open
  // effect — but the dismissal stays: it costs nothing, and a case that ever
  // seeds a second session again cannot leak its board into the next.
  useInteractive.getState().dismissSession("main2");
  useInteractive.getState().dismissSession("sub2");
  // The WHOLE session slice, not just `messages`: the relocated config-block
  // cases (Model / Reasoning / Context, ported from `ChatStream.test.tsx`) seed
  // `sessions` / `historySessions` / `configOptions` / `contextUsage`, and the
  // pane reads all of them for that block. Left seeded, a config case would leak
  // a live session into the pane's own cases — which read the store for the
  // title, the boards AND (now) the config block.
  vi.mocked(loadHistory).mockClear();
  useSessions.setState({
    messages: {},
    activeSessionId: null,
    sessions: [],
    historySessions: [],
    archivedSessions: [],
    spaces: [],
    inTurn: {},
    stopReasons: {},
    closeReasons: {},
    configOptions: {},
    contextUsage: {},
    compacting: {},
    taskNumbers: {},
  });
});

describe("SidePane (the status panel)", () => {
  it("renders NO TODO section and NO config block (config controls live in the composer now)", () => {
    const { container } = render(<SidePane />);
    expect(screen.queryByText("Todos")).toBeNull();
    expect(container.querySelector('[data-testid="session-config-block"]')).toBeNull();
    expect(container.textContent).toBe("");
  });

  it("shows the session title (the first user message, truncated to 80 chars) at the top of the pane", () => {
    // The old chat header's title moved here (the header is gone): the
    // first `user` message, truncated to ~80 chars (the SAME derivation
    // the sidebar rows use).
    const long = "x".repeat(120);
    useSessions.setState({
      activeSessionId: "main1",
      messages: {
        main1: [{ kind: "user", text: long, at: Date.now() }],
      },
    });
    render(<SidePane />);
    const title = screen.getByText(long.slice(0, 80));
    expect(title).toBeTruthy();
    // The title sits ABOVE the Todos section (the pane's top section).
    const todos = screen.queryByText("Todos");
    expect(todos).toBeNull(); // no todos — but the title still renders
    // (the title is NOT data-gated on todos).
  });

  it("falls back to the Space's base name when the session has no user message yet", () => {
    useSessions.setState({
      activeSessionId: "main1",
      sessions: [
        {
          sessionId: "main1",
          cwd: "/tmp/MyProject",
          capabilities: {},
          archived: false,
        },
      ],
      messages: {},
    });
    render(<SidePane />);
    // No `user` message → the title is the active session's cwd's base
    // name (a session whose cwd is no known Space still shows its
    // folder's base name).
    expect(screen.getByText("MyProject")).toBeTruthy();
  });

  it("shows the GENERATED title in place of the message truncation (a titled session is labelled by its title)", () => {
    // The naming pass writes a real title; the pane must show IT, not the
    // first prompt's first 80 chars. The message is deliberately longer
    // and completely different, so the assertion cannot pass by accident.
    const longPrompt =
      "Please implement the session naming port across the store, the sidebar and the header, with tests for every case";
    useSessions.setState({
      activeSessionId: "main1",
      sessions: [
        {
          sessionId: "main1",
          cwd: "/tmp/MyProject",
          capabilities: {},
          archived: false,
          title: "Porting the session namer",
        },
      ],
      messages: {
        main1: [{ kind: "user", text: longPrompt, at: Date.now() }],
      },
    });
    render(<SidePane />);
    expect(screen.getByText("Porting the session namer")).toBeTruthy();
    expect(screen.queryByText(longPrompt.slice(0, 80))).toBeNull();
  });

  it("reads the stored title from the ARCHIVED membership (the title lookup walks all three session lists)", () => {
    // A session opened from the Archived section has no `sessions` entry;
    // its title is read off `archivedSessions` exactly as its `cwd` is.
    useSessions.setState({
      activeSessionId: "arch1",
      sessions: [],
      historySessions: [],
      archivedSessions: [
        {
          sessionId: "arch1",
          cwd: "/tmp/MyProject",
          capabilities: {},
          archived: true,
          title: "A titled archived session",
        },
      ],
      messages: {
        arch1: [{ kind: "user", text: "Archive the logs", at: Date.now() }],
      },
    });
    render(<SidePane />);
    expect(screen.getByText("A titled archived session")).toBeTruthy();
    expect(screen.queryByText("Archive the logs")).toBeNull();
  });

  it("still truncates the first user message when the session's title is explicitly null", () => {
    // `title: null` is the shape the backend writes before the naming pass
    // (and when naming is off) — the OLD derivation must survive it
    // untouched, or every untitled session loses its label.
    const prompt = "Refactor the parser so the grammar is table-driven";
    useSessions.setState({
      activeSessionId: "main1",
      sessions: [
        {
          sessionId: "main1",
          cwd: "/tmp/MyProject",
          capabilities: {},
          archived: false,
          title: null,
        },
      ],
      messages: { main1: [{ kind: "user", text: prompt, at: Date.now() }] },
    });
    render(<SidePane />);
    expect(screen.getByText(prompt)).toBeTruthy();
  });

  it("renders the Todos section (label + N/M + progress) when there are open todos", () => {
    useSessions.setState({ activeSessionId: "main1" });
    useInteractive.getState().applyTodoUpdate("main1", {
      source: "main",
      todos: [
        { content: "a", status: "pending" },
        { content: "b", status: "completed" },
      ],
    });
    const { container } = render(<SidePane />);
    // The section label + the open-count derivation (1 of 2 open).
    expect(screen.getByText("Todos")).toBeTruthy();
    expect(screen.getByText("1/2")).toBeTruthy();
    const indicator = container.querySelector('[data-slot="progress-indicator"]');
    expect(indicator).not.toBeNull();
  });

  it("hides the Todos section when all todos are completed", () => {
    useSessions.setState({ activeSessionId: "main1" });
    useInteractive.getState().applyTodoUpdate("main1", {
      source: "main",
      todos: [
        { content: "a", status: "completed" },
        { content: "b", status: "completed" },
      ],
    });
    render(<SidePane />);
    expect(screen.queryByText("Todos")).toBeNull();
    expect(screen.queryByText("1/2")).toBeNull();
  });

  // -- The pane holds NO collapse control. The pane toggles are retired (the chrome
  // -- bar now holds the tabs and the window controls and nothing else, pinned by
  // -- `App.test.tsx`'s `the chrome bar holds NO pane toggle and NO app-control
  // -- cluster`). What used to be asserted here — the toggle's corner, its inset
  // -- from the 4px resize handle, the frame's sliver width while collapsed —
  // -- goes with the collapse. The pane's own controls are exactly the resize
  // -- handle. --

  it("the frame renders at the dragged width and holds no collapse control", () => {
    // ORDER-INDEPENDENCE NOTE: `320px` is `DEFAULT_WIDTH`, and this assertion is
    // stable ONLY because the `beforeEach` keeps calling `localStorage.clear()`
    // — `initialWidth()` reads `WIDTH_KEY` ("side-pane-width"), which the drag
    // cases above write. Drop that clear and this case starts depending on file
    // order.
    const { container } = render(<SidePane />);
    const frame = container.firstChild as HTMLElement;
    expect(frame.style.width).toBe("320px");
    // The retired toggle stays retired: absent by its old STABLE hook (its label
    // flipped with a state that no longer exists, so the hook is the query), and
    // absent from the whole document, not merely this frame.
    expect(container.querySelector('[data-testid="right-pane-toggle"]')).toBeNull();
    expect(screen.queryByTestId("right-pane-toggle")).toBeNull();
    // Every label this pane's toggle ever carried, so a rename cannot quietly
    // re-add the control here and leave the hook query vacuous.
    for (const label of ["Collapse side pane", "Expand side pane"]) {
      expect(screen.queryByRole("button", { name: label }), label).toBeNull();
    }
    // And the pane's ONE control is the drag handle, rendered unconditionally.
    expect(container.querySelector(".cursor-col-resize")).toBeTruthy();
  });

  it("flushes the drag width to localStorage on mouseup only (not on every mousemove)", () => {
    const { container } = render(<SidePane />);
    const handle = container.querySelector(".cursor-col-resize") as HTMLElement;
    const line = handle.querySelector("div") as HTMLElement;
    // `pointerdown` (the event carrying `pointerId` — `mousedown` does not
    // in the DOM) starts the drag and captures the pointer.
    fireEvent.pointerDown(handle);
    // Dragging: the line is visible (the class ends with `opacity-100`;
    // the non-drag class ends with `hover:opacity-100` — anchor at the end).
    expect(line.className).toMatch(/ opacity-100$/);
    fireEvent.mouseMove(window, { clientX: 300 });
    // The live width updates (320 - 300 clamped to the 240 min) but
    // localStorage is NOT written mid-drag.
    const frame = container.firstChild as HTMLElement;
    expect(frame.style.width).toBe("240px");
    expect(localStorage.getItem("side-pane-width")).toBeNull();
    // The release (captured: delivered to the handle even outside the
    // webview) flushes the width ONCE and ends the drag.
    fireEvent.pointerUp(handle);
    expect(localStorage.getItem("side-pane-width")).toBe("240");
    expect(line.className).not.toMatch(/ opacity-100$/);
  });

  it("still ends the drag and flushes the width when releasePointerCapture throws", () => {
    const { container } = render(<SidePane />);
    const handle = container.querySelector(".cursor-col-resize") as HTMLElement;
    const line = handle.querySelector("div") as HTMLElement;
    // An expired `pointerId` / non-compliant webview: `releasePointerCapture`
    // throws — the drag must still end (the width must still flush; `dragging`
    // must NOT stick on).
    const release = vi
      .spyOn(handle, "releasePointerCapture")
      .mockImplementation(() => {
        throw new Error("InvalidPointerId");
      });
    try {
      fireEvent.pointerDown(handle);
      expect(line.className).toMatch(/ opacity-100$/);
      fireEvent.mouseMove(window, { clientX: 300 });
      fireEvent.pointerUp(handle);
      expect(line.className).not.toMatch(/ opacity-100$/);
      expect(localStorage.getItem("side-pane-width")).toBe("240");
    } finally {
      release.mockRestore();
    }
  });

  it("ends the drag on window blur (a release outside the webview)", () => {
    const { container } = render(<SidePane />);
    const handle = container.querySelector(".cursor-col-resize") as HTMLElement;
    const line = handle.querySelector("div") as HTMLElement;
    fireEvent.pointerDown(handle);
    expect(line.className).toMatch(/ opacity-100$/);
    fireEvent.mouseMove(window, { clientX: 300 });
    // The pointer is lost (released outside the webview): `blur` must end
    // the drag (it does NOT leave `dragging` stuck on).
    fireEvent.blur(window);
    expect(line.className).not.toMatch(/ opacity-100$/);
    expect(localStorage.getItem("side-pane-width")).toBe("240");
  });

  it("does not mount session config controls in the side pane (they live in ComposerRow)", () => {
    useSessions.setState({
      activeSessionId: "s1",
      sessions: [{ sessionId: "s1", cwd: "/home/u/proj", capabilities: {}, archived: false }],
      configOptions: {
        s1: [
          {
            id: "model",
            name: "Model",
            type: "select",
            currentValue: "acme/alpha",
            options: [{ value: "acme/alpha", name: "acme/Alpha" }],
          },
        ],
      },
      contextUsage: { s1: { used: 53760, window: 128000 } },
    });
    const { container } = render(<SidePane />);
    expect(container.querySelector('[data-testid="session-config-block"]')).toBeNull();
    expect(container.querySelector('[data-testid="context-usage-bar"]')).toBeNull();
  });

  // --- The session's cost line (issue #87) ---
  //
  // Both cases reset `cost` THEMSELVES, as their first statement, and seed under
  // `main1`. The reset is the load-bearing half: the file-level `beforeEach`
  // happens to dismiss `main1` (and NOT `s1`, the id `seedLiveSession` uses), so
  // relying on that cleanup would make these cases correct only while nobody
  // reorders or re-scopes it. Seeding under `main1` is the second line of defence.

  it("shows the session's cost line UNDER the session title and ABOVE the todo board (#87)", () => {
    useInteractive.setState({ cost: {} });
    useSessions.setState({
      activeSessionId: "main1",
      messages: { main1: [{ kind: "user", text: "the prompt", at: 1 }] },
    });
    useInteractive.getState().applyTodoUpdate("main1", {
      source: "main",
      todos: [{ content: "a", status: "pending" }],
    });
    // A figure the provider reported (0.15 sits above the sub-cliff band, so the
    // two-decimal form is what the line prints).
    useInteractive.getState().applyCost("main1", { costUsd: 0.15 });
    const { container } = render(<SidePane />);

    const stats = container.querySelector('[data-testid="session-stats"]') as HTMLElement;
    const cost = container.querySelector('[data-testid="session-cost"]') as HTMLElement;
    expect(stats).toBeTruthy();
    expect(cost?.textContent).toBe("$0.15");

    // DOM ORDER among the scroll column's children: title → stats (cost) → todos.
    const children = Array.from(stats.parentElement!.children);
    const titleIndex = children.findIndex((el) => el.contains(screen.getByText("the prompt")));
    const statsIndex = children.indexOf(stats);
    const todosIndex = children.findIndex((el) => el.contains(screen.getByText("Todos")));
    expect(titleIndex).toBeGreaterThanOrEqual(0);
    expect(statsIndex).toBe(titleIndex + 1);
    expect(statsIndex).toBeLessThan(todosIndex);
  });

  it("renders NO cost element when the session has no figure (no $0.00, no extra gap-child) (#87)", () => {
    useInteractive.setState({ cost: {} });
    useSessions.setState({
      activeSessionId: "main1",
      messages: { main1: [{ kind: "user", text: "the prompt", at: 1 }] },
    });
    useInteractive.getState().applyTodoUpdate("main1", {
      source: "main",
      todos: [{ content: "a", status: "pending" }],
    });
    // Frames that carried NO figure — the ordinary live case (T08's probe P6:
    // absence is per-call). This must NOT become a `$0.00` row.
    useInteractive.getState().applyCost("main1", { costUsd: null });
    const { container } = render(<SidePane />);

    expect(container.querySelector('[data-testid="session-cost"]')).toBeNull();
    // No dollar text anywhere in the pane (the config block carries none), so a
    // phantom `$0.00` cannot hide behind a wrapper.
    expect(screen.queryByText(/\$/)).toBeNull();
    // And the scroll column gained NO child: with a title and a todo board it
    // holds exactly the two it always held. This is the issue-#86 class of bug —
    // an empty child that still eats a `gap-4` slot.
    const column = container.querySelector(".overflow-y-auto > div") as HTMLElement;
    expect(column.children).toHaveLength(2);
  });
});

describe("SidePane — the Task badge in the title (D5/D6/D7)", () => {
  // The Side pane's header IS a title element of its own (`SessionListRow` is not
  // involved), so this surface takes `TaskNumberBadge` directly. Two things are
  // pinned here that the component test of the badge itself cannot pin: WHERE it
  // sits (first child inside the masked title div, before the title's text node)
  // and what it costs (NOTHING — the scroll column stays at two children and the
  // cost line stays the child immediately after the title's).
  //
  // The nesting proof is `getByText` and not `textContent`: `textContent` IS
  // recursive, so a badged title reads `"T7the prompt"`, while testing-library's
  // `getNodeText` — what `getByText` matches on — concatenates only an element's
  // DIRECT text nodes, so the title div still resolves for its own title.

  it("shows T{n} before the title for a linked Session, nested inside the masked title div", () => {
    useInteractive.setState({ cost: {} });
    useSessions.setState({
      activeSessionId: "main1",
      messages: { main1: [{ kind: "user", text: "the prompt", at: 1 }] },
      taskNumbers: { main1: { number: 7, stageSlug: "research" } },
    });
    const { container } = render(<SidePane />);

    // THE NESTING PROOF: the title still resolves by its own text even though
    // the badge is inside it. If the badge ever becomes a SIBLING of this div the
    // assertion below still holds but the child-count one does not — both are
    // here on purpose.
    const title = screen.getByText("the prompt");
    // `textContent` IS recursive, so a badged title carries the badge's `T7`
    // first — the reading order the user gets (D7).
    expect(title.textContent).toBe("T7the prompt");
    // And the badge is the div's FIRST child, with the title's text node after
    // it — not appended, not wrapped.
    expect(title.firstChild).toBe(title.firstElementChild);
    expect(title.firstElementChild!.textContent).toBe("T7");
    expect(title.lastChild!.nodeType).toBe(Node.TEXT_NODE);
    // The tooltip is the FROZEN lane (D12): the Stage the link was made in, not
    // where the card sits now.
    expect(title.firstElementChild!.getAttribute("title")).toBe(
      "Task T7 — started in research",
    );
    // Nested, not a sibling: the column's FIRST child is still the title div
    // itself, so the badge is inside it and not a new column child.
    const column = container.querySelector(
      ".overflow-y-auto > div",
    ) as HTMLElement;
    expect(column.children[0]).toBe(title);
  });

  it("costs NO scroll-column child: the badge leaves the column at two and the cost line right after the title", () => {
    // The reason the badge is nested and not a sibling. The column's child count
    // is pinned at 2 and the cost line is pinned to be the child immediately
    // after the title's; a third child (or a badge pushed in between) reddens a
    // #86-class gap pin on EVERY badged pane.
    useInteractive.setState({ cost: {} });
    useSessions.setState({
      activeSessionId: "main1",
      messages: { main1: [{ kind: "user", text: "the prompt", at: 1 }] },
      taskNumbers: { main1: { number: 7, stageSlug: "research" } },
    });
    useInteractive.getState().applyCost("main1", { costUsd: 0.15 });
    const { container } = render(<SidePane />);

    const stats = container.querySelector('[data-testid="session-stats"]') as HTMLElement;
    expect(container.querySelector('[data-testid="session-cost"]')?.textContent).toBe("$0.15");
    const column = stats.parentElement as HTMLElement;
    expect(column.children).toHaveLength(2);
    expect(column.children[0]).toBe(screen.getByText("the prompt"));
    expect(column.children[1]).toBe(stats);
  });

  it("renders no badge for a Session the map has no row for (absent, not T-undefined)", () => {
    // The map's missing key is the whole negative answer (the Rust read INNER
    // JOINs `tasks`, so an unlinked Session sends no row at all). A `T` with no
    // number behind it is the failure mode this pins.
    useInteractive.setState({ cost: {} });
    useSessions.setState({
      activeSessionId: "main1",
      messages: { main1: [{ kind: "user", text: "the prompt", at: 1 }] },
      taskNumbers: { other_session: { number: 9, stageSlug: null } },
    });
    render(<SidePane />);
    const title = screen.getByText("the prompt");
    // Unchanged from a badge-less pane: no `T` text, and no element inside the
    // title div at all (`TaskNumberBadge` returns `null`, so it eats no `gap`).
    expect(title.textContent).toBe("the prompt");
    expect(title.firstElementChild).toBeNull();
    expect(screen.queryByText(/^T\d+$/)).toBeNull();
  });

  it("renders no badge with NO active Session (the map holds rows, `taskBadgeOf` has no id to read)", () => {
    // `taskBadgeOf` takes `string | null` precisely so this case needs no local
    // guard in the pane — and the pane's whole-frame text is the proof: the
    // config block's ONE stub label, exactly as it was before the badge existed.
    useInteractive.setState({ cost: {} });
    useSessions.setState({
      activeSessionId: null,
      taskNumbers: { main1: { number: 7, stageSlug: "research" } },
    });
    const { container } = render(<SidePane />);
    expect(container.textContent).toBe("");
  });
});
