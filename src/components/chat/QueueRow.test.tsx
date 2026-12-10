import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import QueueRow from "./QueueRow";
import { useQueuedPrompts, type QueuedPrompt } from "../../store/queuedPrompts";
import { reconcile, recordBatch } from "../../lib/draftMarkerLedger";
import {
  imageMarker,
  type ChatComposerAttachment,
} from "../../lib/chatAttachments";

/**
 * FULL matchMedia stub (the `braille-loader.test.tsx` / `ChatStream.test.tsx`
 * idiom). This jsdom exposes the `window.matchMedia` PROPERTY but no function
 * behind it (`"matchMedia" in window === true`, `typeof window.matchMedia ===
 * "undefined"`), so a component that only tests `in window` throws the moment
 * it calls it; the component under test guards with `typeof … !== "function"`
 * and needs the function installed here either way.
 */
function installMatchMediaStub(reduced: boolean) {
  const impl = ((q: string) => ({
    matches: q === "(prefers-reduced-motion: reduce)" ? reduced : false,
    media: q,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    addListener: vi.fn(),
    removeListener: vi.fn(),
    dispatchEvent: vi.fn(),
  })) as unknown as (q: string) => MediaQueryList;
  if (typeof window.matchMedia !== "function") {
    window.matchMedia = impl;
  }
  return vi.spyOn(window, "matchMedia").mockImplementation(impl);
}

interface FakeSubscribingMediaQueryList {
  matches: boolean;
  media: string;
  listeners: Array<() => void>;
}

/**
 * The SUBSCRIBING stub — the registry pattern from
 * `src/hooks/usePrefersReducedMotion.test.ts`, copied because this file's
 * `installMatchMediaStub` above returns `vi.fn()` stubs for
 * `addEventListener`/`removeEventListener` and DISCARDS the listeners, so it
 * cannot fire a `change` event. A mid-session OS toggle is only drivable by a
 * stub that records its listeners and replays them, which is exactly what the
 * hook's `change` subscription needs.
 */
const subscribingRegistry: FakeSubscribingMediaQueryList[] = [];

function installSubscribingMatchMediaStub(reduced: boolean) {
  subscribingRegistry.length = 0;
  const impl = ((query: string): MediaQueryList => {
    const mql: FakeSubscribingMediaQueryList = {
      matches: query === "(prefers-reduced-motion: reduce)" ? reduced : false,
      media: query,
      listeners: [],
    };
    const listeners = mql.listeners;
    // `vi.restoreAllMocks()` (afterEach) never sees these — plain closures, so
    // the recorded listeners survive to the `emitChange` step.
    const queryList = {
      get matches() {
        return mql.matches;
      },
      set matches(value: boolean) {
        mql.matches = value;
      },
      media: query,
      addEventListener: (_type: string, listener: () => void) => {
        listeners.push(listener);
      },
      removeEventListener: (_type: string, listener: () => void) => {
        const index = listeners.indexOf(listener);
        if (index >= 0) listeners.splice(index, 1);
      },
      addListener: (listener: () => void) => {
        listeners.push(listener);
      },
      removeListener: (listener: () => void) => {
        const index = listeners.indexOf(listener);
        if (index >= 0) listeners.splice(index, 1);
      },
      dispatchEvent: () => true,
      onchange: null,
    };
    subscribingRegistry.push(mql);
    return queryList as unknown as MediaQueryList;
  }) as unknown as (query: string) => MediaQueryList;
  if (typeof window.matchMedia !== "function") {
    window.matchMedia = impl;
  }
  vi.spyOn(window, "matchMedia").mockImplementation(impl);
}

/** Flip the recorded query's answer and dispatch `change`, as an OS toggle would. */
function emitChange(matches: boolean) {
  const mql = subscribingRegistry[0];
  if (mql === undefined) throw new Error("no MediaQueryList was created");
  mql.matches = matches;
  act(() => {
    mql.listeners.forEach((listener) => listener());
  });
}

const SESSION = "s-queue";

function attachment(id: string): ChatComposerAttachment {
  return {
    id,
    file: new File(["x"], `${id}.png`, { type: "image/png" }),
    filename: `${id}.png`,
    mimeType: "image/png",
    sizeBytes: 1,
    objectUrl: `blob:mock-${id}.png`,
  };
}

function prompt(over: Partial<QueuedPrompt> = {}): QueuedPrompt {
  return {
    id: "p1",
    text: "fix the flaky test",
    attachments: [],
    state: "queued",
    ...over,
  };
}

/** The store is the ONLY source of the entry (the row reads `prompt.state` /
 *  `prompt.leaving` from it), so the harness mirrors what `QueueRows` does. */
function Harness({ sessionId }: { sessionId: string }) {
  const list = useQueuedPrompts((s) => s.bySession[sessionId]);
  return (
    <>
      {(list ?? []).map((p) => (
        <QueueRow key={p.id} sessionId={sessionId} prompt={p} />
      ))}
    </>
  );
}

// `act` on every seed: a `setState` that lands while a tree from the PREVIOUS
// test is still mounted re-renders it outside `act`, and React's warning is
// attributed to whichever test happens to be running — a wall of stderr on
// unrelated tests.
function seed(...prompts: QueuedPrompt[]) {
  act(() => useQueuedPrompts.setState({ bySession: { [SESSION]: prompts } }));
}

function entry(id = "p1"): QueuedPrompt | undefined {
  return useQueuedPrompts.getState().bySession[SESSION]?.find((p) => p.id === id);
}

beforeAll(() => {
  URL.createObjectURL = vi.fn((file: File) => `blob:mock-${file.name}`);
  URL.revokeObjectURL = vi.fn();
});

beforeEach(() => {
  installMatchMediaStub(false);
  seed(prompt());
});

afterEach(() => {
  vi.restoreAllMocks();
  act(() => useQueuedPrompts.setState({ bySession: {} }));
});

describe("QueueRow display state", () => {
  it("renders the Queued label as its own element, separate from the text", () => {
    render(<Harness sessionId={SESSION} />);
    const label = screen.getByText("Queued");
    // Its OWN element — never `"Queued: " + text`, or selecting the row's text
    // drags the label with it.
    expect(label.textContent).toBe("Queued");
    expect(label.tagName).toBe("SPAN");
    expect(screen.getByText("fix the flaky test")).toBeTruthy();
    expect(label.textContent).not.toContain("fix the flaky test");
  });

  it("wears the composer island's surface and introduces no other background", () => {
    render(<Harness sessionId={SESSION} />);
    const classes = screen
      .getByTestId("queue-row")
      .className.split(/\s+/)
      .filter((c) => c.includes("bg-"));
    // The palette pin: `bg-composer` is the token the response band and the
    // composer wear, and a row that invents a token fails
    // `paletteCompleteness.test.ts`.
    expect(classes).toEqual(["bg-composer"]);
  });

  it("shows the attachment count with a paperclip, not thumbnails", () => {
    seed(prompt({ attachments: [attachment("a1"), attachment("a2")] }));
    const { container } = render(<Harness sessionId={SESSION} />);
    expect(screen.getByText("2")).toBeTruthy();
    expect(screen.getByRole("img", { name: "2 image attachments" })).toBeTruthy();
    // No thumbnails in a one-line row — they belong to the editor.
    expect(container.querySelector("img")).toBeNull();
  });

  it("marks a failed entry with the existing destructive colour", () => {
    seed(prompt({ failed: true }));
    render(<Harness sessionId={SESSION} />);
    const label = screen.getByText("Failed");
    expect(label.className).toContain("text-destructive");
    // A failed entry is LIVE — its text still shows, it never sends by itself.
    expect(screen.getByText("fix the flaky test")).toBeTruthy();
  });

  it("enters edit when the row body is clicked", () => {
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByTestId("queue-row-body"));
    const box = screen.getByRole("textbox") as HTMLTextAreaElement;
    expect(box.value).toBe("fix the flaky test");
    expect(entry()?.state).toBe("editing");
  });

  it("enters edit when the pencil is clicked", () => {
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByRole("button", { name: "Edit queued prompt" }));
    expect(screen.getByRole("textbox")).toBeTruthy();
    expect(entry()?.state).toBe("editing");
  });

  it("renders the Send now icon when onSendNow is provided and hides it while leaving", () => {
    const onSendNow = vi.fn();
    const { rerender } = render(
      <QueueRow sessionId={SESSION} prompt={prompt()} onSendNow={onSendNow} />,
    );
    const sendBtn = screen.getByRole("button", { name: "Send queued prompt now" });
    fireEvent.click(sendBtn);
    expect(onSendNow).toHaveBeenCalledTimes(1);

    rerender(
      <QueueRow
        sessionId={SESSION}
        prompt={prompt({ leaving: "sent" })}
        onSendNow={onSendNow}
      />,
    );
    expect(screen.queryByRole("button", { name: "Send queued prompt now" })).toBeNull();
  });

  it("marks the entry as leaving-deleted when the trash is clicked", async () => {
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByRole("button", { name: "Delete queued prompt" }));
    expect(entry()?.leaving).toBe("deleted");
    // Still in the DOM — the exit is driven by `leaving`, not by removal.
    expect(screen.getByTestId("queue-row")).toBeTruthy();
    // Awaiting the drain inside `act` (via `waitFor`): the exit animation lands
    // ~0.3s later, and letting it fire after this test returns updates the
    // harness outside `act` and floods the NEXT test's stderr with warnings.
    await waitFor(() =>
      expect(useQueuedPrompts.getState().bySession[SESSION]).toBeUndefined(),
    );
  });
});

describe("QueueRow inline editor", () => {
  function openEditor() {
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByTestId("queue-row-body"));
    return screen.getByRole("textbox") as HTMLTextAreaElement;
  }

  it("leaves edit on Escape AND stops the keydown from bubbling", () => {
    const outer = vi.fn();
    render(
      <div data-testid="outer" onKeyDown={outer}>
        <Harness sessionId={SESSION} />
      </div>,
    );
    fireEvent.click(screen.getByTestId("queue-row-body"));
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Escape" });
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(entry()?.state).toBe("queued");
    // `ChatStream`'s window-level listener answers Escape with `session/cancel`
    // whenever `inTurn` — exactly while rows are on screen.
    expect(outer).not.toHaveBeenCalled();
  });

  it("disables Save for an empty edit", () => {
    const box = openEditor();
    fireEvent.change(box, { target: { value: "   " } });
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("disables Save when nothing but an image marker is left and no attachment exists", () => {
    // `[image-1]` — the CURRENT spelling, because that is what the writer emits
    // and what the marker-only rule exists for. A bare `image-1` in this box
    // would NOT prove anything different either: D3 keeps all three spellings
    // readable, so `draftIsMarkerOnly("image-1")` is true as well (measured) and
    // Save is disabled for it by the SAME rule. Bare reads as prose only inside a
    // longer draft; a box holding nothing but `image-1` names no attachment
    // either way.
    const box = openEditor();
    fireEvent.change(box, { target: { value: "[image-1]" } });
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it("Save writes the new text to the store and leaves edit", () => {
    const box = openEditor();
    fireEvent.change(box, { target: { value: "fix the OTHER flaky test" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(entry()?.text).toBe("fix the OTHER flaky test");
    expect(entry()?.state).toBe("queued");
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("Save clears a failed entry (saving an edit IS the retry)", () => {
    seed(prompt({ failed: true }));
    const box = openEditor();
    fireEvent.change(box, { target: { value: "retry with a fresh idea" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(entry()?.failed).toBeUndefined();
    expect(entry()?.text).toBe("retry with a fresh idea");
  });

  it("Save runs on Enter, and Shift+Enter keeps editing", () => {
    const box = openEditor();
    fireEvent.change(box, { target: { value: "first line" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(entry()?.text).toBe("first line");
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("Shift+Enter does not save", () => {
    const box = openEditor();
    fireEvent.change(box, { target: { value: "draft still" } });
    fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
    expect(entry()?.text).toBe("fix the flaky test");
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("draft still");
    expect((screen.getByRole("button", { name: "Save" }) as HTMLButtonElement).disabled).toBe(
      false,
    );
  });

  it("Cancel discards the draft and leaves the entry as found", () => {
    const box = openEditor();
    fireEvent.change(box, { target: { value: "abandoned" } });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(entry()?.text).toBe("fix the flaky test");
    expect(entry()?.state).toBe("queued");
    expect(entry()?.leaving).toBeUndefined();
  });

  it("re-opening the editor after a Cancel starts from the stored text", () => {
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByTestId("queue-row-body"));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "abandoned" } });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.click(screen.getByTestId("queue-row-body"));
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe(
      "fix the flaky test",
    );
  });

  it("removing an attachment drops the store entry's copy AND renumbers the draft", () => {
    // THE LEDGER IS BUILT BY THE PRODUCER, not hand-written. `recordBatch` is what
    // `useChatAttachments` calls at staging time, and `imageMarker(1)` is 9
    // characters — `[image-1]` at 0 is `0..9`, not the `0..8` this fixture used to
    // carry. A hand-written offset that disagrees with the producer still PASSES,
    // because `reconcile` case 2 silently re-anchors it, so the test looked like it
    // pinned the offsets while pinning nothing: a future `recordBatch` regression
    // would not redden it. Deriving the fixture removes the drift.
    //
    // THE TWO STAGING EVENTS are what the producer sees here, in order: one image
    // staged into an empty draft (`first: 1, count: 1`), then a second one staged
    // after the text that already held the first (`first: 2, count: 1`). The
    // SECOND EVENT's `batchStart` is derived, not counted — `useChatAttachments`
    // locates the inserted marker text in the string it just built
    // (`inserted.text.indexOf(markers, …)`) rather than assuming a stride, and a
    // fixture that counts characters by hand is exactly the drift this removes.
    const text = "[image-1] and [image-2]";
    const spans = recordBatch(
      recordBatch([], 0, 1, 1),
      text.indexOf(imageMarker(2)),
      2,
      1,
    );
    // PINNED, so the derivation above cannot silently become a second copy of the
    // bug it was written to remove. The second marker sits at 14..23, because the
    // user's own `" and "` between the two staged markers is four characters and
    // `imageMarker(n)` is nine — the `13..21` / `13..22` figures this file used to
    // carry were wrong in both directions.
    expect(spans).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 14, end: 23 },
    ]);
    seed(
      prompt({
        // THE WRITER'S SPELLING, and the ledger the composer recorded when it
        // inserted them. Without the ledger this case would take the legacy
        // whole-draft-regex path and land on the SAME string — which is exactly why
        // the two paths have to be told apart by a test rather than assumed
        // equivalent.
        text,
        attachments: [attachment("a1"), attachment("a2")],
        markerSpans: spans,
      }),
    );
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByTestId("queue-row-body"));
    fireEvent.click(screen.getAllByLabelText("Remove image attachment")[0]);
    expect(
      useQueuedPrompts.getState().bySession[SESSION]?.[0].attachments.map((a) => a.id),
    ).toEqual(["a2"]);
    // Position 1 was computed BEFORE the filter, so `[image-1]` went with the
    // thumbnail (seam and all) and `[image-2]` came down to name the surviving
    // picture.
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe(
      "and [image-1]",
    );
  });

  // ── Card #102: the queued path's thumbnail removal touches ONLY real markers ─
  //
  // `QueueRowEditor.handleRemoveAttachment` used to call `renumberImageMarkers`,
  // a whole-draft regex keyed on `(text, number)` alone: it deletes or decrements
  // EVERY `image-<N>` above the removed position, PROSE INCLUDED, and
  // `usePromptQueueFlusher` then sends the mangled text verbatim. The composer
  // was fixed for this on this branch by `lib/draftMarkerLedger.ts`; the queue
  // path is fixed by CARRYING that ledger across the fork (the spans are recorded
  // by `useChatAttachments` before `send()` forks into the queue, and were being
  // dropped at the fork).
  it("removing a QUEUED thumbnail leaves PROSE that says `image-<N>` alone (card #102)", () => {
    // DERIVED FROM THE PRODUCER, for the same reason as the case above: the
    // hand-written offsets this used to carry (`{5,13}` and `{19,27}`) were one
    // short of the truth on `end` for both spans, because `imageMarker(n)` is NINE
    // characters and the prose between the markers is what the comment called
    // `0..8` / `9..17` — a batch-stride figure, not what `recordBatch` emits for
    // markers the user separated with their own words. `reconcile` re-anchors a
    // wrong offset silently, so those fixtures passed while pinning nothing.
    const text = "look [image-1] then [image-2], we used image-2 in the benchmark";
    const at1 = text.indexOf(imageMarker(1));
    const at2 = text.indexOf(imageMarker(2));
    seed(
      prompt({
        // `image-2` in the second clause is the user's PROSE, not a marker: the
        // writer put its markers at `at1` and `at2` — the two bounded, bracketed
        // spellings — and nowhere else.
        text,
        attachments: [attachment("a1"), attachment("a2")],
        markerSpans: [
          { n: 1, start: at1, end: at1 + imageMarker(1).length },
          { n: 2, start: at2, end: at2 + imageMarker(2).length },
        ],
      }),
    );
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByTestId("queue-row-body"));
    fireEvent.click(screen.getAllByLabelText("Remove image attachment")[0]);
    // The real marker went with its thumbnail; the prose survived byte-for-byte.
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe(
      "look then [image-1], we used image-2 in the benchmark",
    );
  });

  // ── THE SECOND REMOVAL, AND THE UNSAVED EDIT ────────────────────────────
  //
  // `handleRemoveAttachment` computed its rewrite from the STORE's `prompt.text`
  // and `prompt.markerSpans` and then guarded the write with
  // `current === prompt.text`. `removeAttachment` never updates `text`, so after
  // the FIRST ✕ the guard's premise is false for every ✕ after it — the second
  // rewrite was discarded. Both sequences below reach that by a different route:
  // one ✕ after another in the same editing session, and an unsaved prose edit
  // before a ✕. The composer's own removal (`useChatAttachments:468-528`) has no
  // such guard: it splices the live draft, writes the survivor ledger back to
  // `markerSpansRef`, and re-baselines. That is the shape these two pin.
  it("a SECOND thumbnail removal still renumbers — the draft is rewritten twice, not once", () => {
    // THREE pictures, TWO removals, so the survivor's renumber is observable:
    // what is left has to be renumbered TWICE (#3 → #2 → #1) and the draft has
    // to end up holding exactly ONE marker. Two images would end at zero markers
    // and could not tell "the second rewrite ran" from "nothing ran at all".
    //
    // The ledger is the PRODUCER's shape, not hand-written offsets: one batch of
    // three staged into an empty draft, marker texts joined by `" "` the way
    // `stageFiles` builds them (`recordBatch`'s RULE 1 walks them for exactly
    // that reason).
    const text = "[image-1] [image-2] [image-3]";
    const spans = recordBatch([], 0, 1, 3);
    expect(spans).toEqual([
      { n: 1, start: 0, end: 9 },
      { n: 2, start: 10, end: 19 },
      { n: 3, start: 20, end: 29 },
    ]);
    seed(
      prompt({
        text,
        attachments: [attachment("a1"), attachment("a2"), attachment("a3")],
        markerSpans: spans,
      }),
    );
    const box = openEditor();
    // Every badge carries the same aria-label, so the FIRST thumbnail is always
    // index 0: after a removal the next survivor slides into that slot.
    fireEvent.click(screen.getAllByLabelText("Remove image attachment")[0]);
    expect(box.value).toBe("[image-1] [image-2]");
    expect(entry()!.attachments.map((a) => a.id)).toEqual(["a2", "a3"]);
    // THE SECOND ✕, in the SAME editing session. This is the click that used to
    // be discarded: the draft no longer equalled `prompt.text` (`removeAttachment`
    // never rewrites it), so `setDraft((current) => current === prompt.text ?
    // rewritten : current)` threw the new rewrite away — the thumbnail left while
    // its `[image-N]` stayed in the draft and the survivor kept its old number.
    fireEvent.click(screen.getAllByLabelText("Remove image attachment")[0]);
    // EXACTLY ONE marker survives, renumbered down to the one thumbnail left, and
    // neither removed picture is referenced.
    expect(box.value).toBe("[image-1]");
    expect(box.value.match(/\[image-\d+\]/g) ?? []).toEqual(["[image-1]"]);
    expect(box.value).not.toContain("image-3");
    expect(entry()!.attachments.map((a) => a.id)).toEqual(["a3"]);
  });

  it("an UNSAVED prose edit is not folded in nor discarded: the rewrite lands on the live draft", () => {
    const text = "[image-1] and [image-2]";
    const spans = recordBatch(
      recordBatch([], 0, 1, 1),
      text.indexOf(imageMarker(2)),
      2,
      1,
    );
    seed(
      prompt({
        text,
        attachments: [attachment("a1"), attachment("a2")],
        markerSpans: spans,
      }),
    );
    const box = openEditor();
    // `image-2` typed as PROSE, unbracketed and after the real marker. It is the
    // shape the ledger exists for: the writer put its markers at the two
    // bracketed positions and nowhere else, so a whole-draft regex keyed on
    // `(text, number)` would delete or decrement THIS sentence.
    fireEvent.change(box, {
      target: { value: "[image-1] and [image-2] we used image-2 in the benchmark" },
    });
    fireEvent.click(screen.getAllByLabelText("Remove image attachment")[0]);
    // THE PROSE SURVIVES byte-for-byte and the REAL markers renumber, exactly as
    // the no-edit case does. Before the fix this assertion failed on the other
    // side: the unsaved draft was neither folded into the store nor rewritten at
    // all, so the box kept holding `[image-1] and [image-2] …` beside a single
    // thumbnail.
    expect(box.value).toBe(
      "and [image-1] we used image-2 in the benchmark",
    );
    // The entry's OWN text is untouched by an unsaved edit: the ✕ owns the
    // rewrite of what the user can see, and Save remains the only way text
    // reaches the store.
    expect(entry()!.text).toBe(text);
    expect(entry()!.attachments.map((a) => a.id)).toEqual(["a2"]);
  });

  it("an entry with NO ledger rewrites NOTHING (the degrade-to-rewrite-nothing pin)", () => {
    // The degrade decision, pinned. A row that carries no spans — an entry
    // enqueued by an older build, or one a caller built by hand — has NO evidence
    // about where its markers are, so the whole-draft regex is the only tool left
    // and it is exactly the tool that corrupts prose. "Rewrite nothing" is the
    // safe side: the text is untouched, and the only loss is a marker the user can
    // fix by hand. "Rewrite everything" would silently delete a sentence.
    //
    // The queue is NOT persisted (`store/queuedPrompts.ts` is a plain in-memory
    // zustand store with no `persist` middleware), so no on-disk row can predate
    // this change — the only way to land here is a caller that omits the field.
    seed(
      prompt({
        text: "look [image-1] then [image-2], we used image-2 in the benchmark",
        attachments: [attachment("a1"), attachment("a2")],
      }),
    );
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByTestId("queue-row-body"));
    fireEvent.click(screen.getAllByLabelText("Remove image attachment")[0]);
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe(
      "look [image-1] then [image-2], we used image-2 in the benchmark",
    );
    // The attachment still left the entry — the rewrite is what degrades, not the
    // removal.
    expect(entry()!.attachments.map((a) => a.id)).toEqual(["a2"]);
  });

  // ── A MALFORMED SPAN LIST, split by what `reconcile` ACTUALLY does with it ─
  //
  // One test used to cover all of this under the title "cannot corrupt text
  // (out-of-range / unsorted / bad numbers)", which described DROPPING every junk
  // shape. That was not what ran: `reconcile` case 2 RE-ANCHORS a span whose
  // NUMBER resolves onto the unique bounded marker of that number, so a junk
  // OFFSET is repaired and the rewrite proceeds over it. Only a number with
  // nothing to resolve to (`NaN`, `99`) is dropped. The two cases below pin both
  // halves against the LEDGER, because the re-anchor is the interesting behaviour
  // and it was invisible while it hid behind a whole-row assertion; the row path
  // is then re-pinned once, below them, over the SAME junk list the old test used.
  it("a span whose NUMBER resolves is RE-ANCHORED, whatever its offsets (ledger case 2)", () => {
    // Measured. The two junk offsets below are the shape `reconcile` has to
    // survive, and they SURVIVE reconciliation: `{n:1,-5,999}` re-anchors onto the
    // real `[image-1]` and `{n:2,27,3}` onto the real `[image-2]`, so removing
    // attachment #1 splices exactly those two windows. The text is never corrupted
    // — but not because the junk was thrown away.
    const text = "look [image-1] then [image-2], we used image-2 in the benchmark";
    const at1 = text.indexOf(imageMarker(1));
    const at2 = text.indexOf(imageMarker(2));
    expect(
      reconcile(
        [
          { n: 1, start: -5, end: 999 },
          { n: 2, start: 27, end: 3 },
        ],
        text,
      ),
    ).toEqual([
      { n: 1, start: at1, end: at1 + imageMarker(1).length },
      { n: 2, start: at2, end: at2 + imageMarker(2).length },
    ]);
  });

  it("a span whose NUMBER cannot resolve is DROPPED (NaN / a number the text does not hold)", () => {
    // THE ARM THE OLD TITLE WAS ACTUALLY ABOUT, and the only one that drops.
    // `imageMarker(Number.NaN)` is the string `"[image-NaN]"`, which is in neither
    // the ledger's identity test nor the re-anchor candidate list, and `99` names
    // no marker in this draft — so both spans fail case 1 AND find no unique hit
    // in case 2. Dropped, not clamped: a wrong position is worse than none.
    const text = "look [image-1] then [image-2], we used image-2 in the benchmark";
    expect(
      reconcile(
        [
          { n: Number.NaN, start: 0, end: 1 },
          { n: 99, start: 5, end: 13 },
        ],
        text,
      ),
    ).toEqual([]);
  });

  it("a MALFORMED span list cannot corrupt text: unresolvable numbers DROP, resolvable ones RE-ANCHOR", () => {
    // The row path, over the SAME list the deleted test used — two unresolvable
    // numbers (dropped) plus two junk offsets on numbers the draft really holds
    // (re-anchored by the cases above). The thumbnail still leaves the entry; the
    // real markers are rewritten through their re-anchored windows; the PROSE
    // `image-2` is untouched byte-for-byte.
    const text = "look [image-1] then [image-2], we used image-2 in the benchmark";
    seed(
      prompt({
        text,
        attachments: [attachment("a1"), attachment("a2"), attachment("a3")],
        markerSpans: [
          { n: 1, start: -5, end: 999 },
          { n: 2, start: 27, end: 3 },
          { n: Number.NaN, start: 0, end: 1 },
          { n: 99, start: 5, end: 13 },
        ],
      }),
    );
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByTestId("queue-row-body"));
    fireEvent.click(screen.getAllByLabelText("Remove image attachment")[0]);
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe(
      "look then [image-1], we used image-2 in the benchmark",
    );
    expect(entry()!.attachments.map((a) => a.id)).toEqual(["a2", "a3"]);
  });

  it("a shifted-out-of-range ledger entry degrades the same way as no ledger", () => {
    // Offsets that point PAST the end of the text: `text.slice` would hand back
    // `""` for the doomed span, which is not a marker of that number, so
    // `reconcile` drops it and nothing is spliced. Pinned separately from the
    // empty list because the two reach the guard by different routes.
    seed(
      prompt({
        text: "look [image-1] then [image-2]",
        attachments: [attachment("a1"), attachment("a2")],
        markerSpans: [
          { n: 1, start: 500, end: 508 },
          { n: 2, start: 600, end: 608 },
        ],
      }),
    );
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByTestId("queue-row-body"));
    fireEvent.click(screen.getAllByLabelText("Remove image attachment")[0]);
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe(
      "look then [image-1]",
    );
  });
});

describe("QueueRow exit paths", () => {
  it("offers NO Edit or Delete affordance while its row is leaving, and its body is not clickable",
    () => {
      // `AnimatePresence mode="popLayout"` keeps an exiting row mounted AND
      // hit-testable for the whole exit (~300 ms), so without this the trash and
      // the body-click still answer during that window: the trash overwrites
      // `leaving: "sent"` (wrong exit direction, and `forget` then releases the
      // object URLs the send path owns), and the body opens an editor whose Save
      // `forget` destroys. The row is animating out — it is no longer a control.
      seed(prompt({ leaving: "sent" }));
      render(<Harness sessionId={SESSION} />);
      expect(screen.queryByRole("button", { name: "Edit queued prompt" })).toBeNull();
      expect(screen.queryByRole("button", { name: "Delete queued prompt" })).toBeNull();
      // The TEXT survives — the exit has to read correctly while it plays.
      expect(screen.getByText("fix the flaky test")).toBeTruthy();
      // The body is not clickable, and clicking where it used to be changes
      // nothing (the store is untouched, so no editor mounts either).
      fireEvent.click(screen.getByTestId("queue-row-body"));
      expect(screen.queryByRole("textbox")).toBeNull();
      expect(entry()?.state).toBe("queued");
      expect(entry()?.leaving).toBe("sent");
    });

  it("is equally inert while leaving as deleted", () => {
    seed(prompt({ leaving: "deleted" }));
    render(<Harness sessionId={SESSION} />);
    expect(screen.queryByRole("button", { name: "Edit queued prompt" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Delete queued prompt" })).toBeNull();
    fireEvent.click(screen.getByTestId("queue-row-body"));
    expect(entry()?.leaving).toBe("deleted");
    expect(entry()?.state).toBe("queued");
  });

  it("calls forget when the exit animation completes", async () => {
    seed(prompt({ leaving: "deleted" }));
    render(<Harness sessionId={SESSION} />);
    await waitFor(
      () => expect(useQueuedPrompts.getState().bySession[SESSION]).toBeUndefined(),
      { timeout: 5000 },
    );
  });

  it("reduced motion sends the trash straight to forget, so no row strands", () => {
    installMatchMediaStub(true);
    render(<Harness sessionId={SESSION} />);
    fireEvent.click(screen.getByRole("button", { name: "Delete queued prompt" }));
    // NO await: with the animation suppressed there is no completion to wait
    // for, so anything but a same-tick `forget` strands this entry `leaving`
    // forever — invisible to the reader, skipped by `takeHead`, and the only
    // remover never called.
    expect(useQueuedPrompts.getState().bySession[SESSION]).toBeUndefined();
  });

  it("reduced motion renders a plain div (no motion wrapper)", () => {
    installMatchMediaStub(true);
    seed(prompt());
    render(<Harness sessionId={SESSION} />);
    const row = screen.getByTestId("queue-row");
    // A `motion.div` writes inline transform/will-change styles on mount; a
    // plain div carries only the class list.
    expect(row.getAttribute("style")).toBeNull();
  });

  it("a mid-session OS toggle to reduce-motion flips a live row to the plain div and same-tick forget still removes a leaving row", () => {
    // The subscription this swap EXISTS to add: the deleted local copy read the
    // query once per render with no listener, so a `change` event could not
    // reach it. This test uses the hook-test registry pattern (see
    // `installSubscribingMatchMediaStub`) because the file's own
    // `installMatchMediaStub` discards listeners and cannot fire `change`.
    installSubscribingMatchMediaStub(false);
    render(<Harness sessionId={SESSION} />);
    // Animated branch: the `motion.div` carries inline styles.
    expect(screen.getByTestId("queue-row").getAttribute("style")).not.toBeNull();
    // The OS flips to reduce-motion while the row is mounted.
    emitChange(true);
    // The static branch took over without any remount: a plain div, no inline
    // styles.
    expect(screen.getByTestId("queue-row").getAttribute("style")).toBeNull();
    // And the flipped row is not stranded: the same-tick `forget` effect covers
    // a row that LEARNED reduced motion mid-session, not just one born with it
    // (same assertion shape as the test above this one — no `await`).
    fireEvent.click(screen.getByRole("button", { name: "Delete queued prompt" }));
    expect(useQueuedPrompts.getState().bySession[SESSION]).toBeUndefined();
  });
});
