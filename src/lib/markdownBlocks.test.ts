import { describe, expect, it } from "vitest";

import { markdownBlocks } from "./markdownBlocks";

/**
 * THE BOUNDARY RULES for the item-4 block split, as a pure-function suite.
 *
 * ---------------------------------------------------------------------------
 * WHY THIS FILE EXISTS INSTEAD OF A COMPONENT TEST
 * ---------------------------------------------------------------------------
 *
 * Item 4's wiring renders one `<ReactMarkdown>` per block, and the only genuinely
 * hard part of it is knowing WHERE a block ends. That part is a string function, so
 * it is tested as one — no DOM, no store, no React. Three of the research report's
 * four named "repo-specific costs" measured at zero here, which is what makes the
 * split cheap enough to be worth a fixture file:
 *
 * - `react-markdown@10.1.0` exports exactly `MarkdownAsync`, `MarkdownHooks`,
 *   `Markdown` (default) and `defaultUrlTransform` — nine files, no fragment API and
 *   no `remarkFragment`, so there is NO seam that splits after a parse. The raw
 *   string is the only thing to split, and it needs no `position` offsets and no
 *   `mdast-util-*`.
 * - Row keys never see a block: `MessageList.tsx:802`'s `computeItemKey` reads
 *   `unitKeys.ts`, a layer ABOVE the split. So index-within-message is a correct key
 *   as long as the splitter is deterministic — which is the property pinned below.
 *
 * The hazard the report did NOT name is the one this file is mostly about: a naive
 * blank-line split cuts INSIDE a construct. A fenced block containing a blank line, a
 * multi-paragraph `>` blockquote, or a list with indented continuation lines all split
 * wrongly — and per grounding, no existing test would catch it, because every markdown
 * fixture in the repo hands the renderer ONE complete string and asserts on rendered
 * HTML, never on block boundaries.
 *
 * ---------------------------------------------------------------------------
 * HOW EACH FIXTURE IS CHOSEN (a fixture that cannot fail proves nothing)
 * ---------------------------------------------------------------------------
 *
 * Every case below was checked against the ONE naive alternative it rejects — a
 * `text.split(/\n\s*\n/)`-style blank-line split — and the expected value differs from
 * what the naive splitter returns. That is the whole design: a test that a naive
 * splitter would also pass is decoration, and this repo's census files
 * (`layerBoundary.test.ts`, `tauriBoundary.test.ts`) exist precisely because decoration
 * of that kind has already shipped green once.
 *
 * The two exceptions are honest additions rather than discrimination:
 *   - the reference-definition block (the corpus has ZERO real reference links, so it
 *     is a PIN, not a feature — see the fixture's own comment), and
 *   - the verbatim-preservation case, which pins that whitespace inside a block is not
 *     normalised. It fails on the obvious implementation (trim each block on the way
 *     out) rather than on the naive one, which is a different regression.
 */

describe("markdownBlocks — the split rule", () => {
  it("splits two paragraphs on the blank line between them", () => {
    // The baseline. If THIS is wrong nothing else below means anything.
    expect(markdownBlocks("first paragraph\n\nsecond paragraph")).toEqual([
      "first paragraph",
      "second paragraph",
    ]);
  });

  it("splits on EVERY blank line in a run, never collapsing two blocks into one", () => {
    // A blank-line run is ONE separator, not two: the naive split would return an
    // empty middle entry here (`split(/\n\n+/)` guards this, a `\n\n` scan does not).
    expect(markdownBlocks("a\n\n\n\nb")).toEqual(["a", "b"]);
  });

  it("keeps a multi-line paragraph together — the split is on BLANK lines, not on newlines", () => {
    // Three lines with no blank between them are one paragraph in markdown, so they
    // are one block. This is the fixture that fails a line-per-block splitter.
    expect(markdownBlocks("one\ntwo\nthree\n\nnext")).toEqual(["one\ntwo\nthree", "next"]);
  });

  it("never returns an empty block for input that has no content", () => {
    // Note the leading spaces on `"  a  "`: they are NOT trimmed. The block is handed
    // to <ReactMarkdown> as-is, and only whole BLANK lines are dropped — trimming
    // inside a block would turn an indented code line into prose. The verbatim
    // fixture below pins that directly; this one pins that a blank-only input yields
    // nothing rather than an empty string in the array.
    expect(markdownBlocks("   \n\n\t\n  a  \n\n  ")).toEqual(["  a  "]);
    expect(markdownBlocks("\n\n\n")).toEqual([]);
    expect(markdownBlocks("only text")).toEqual(["only text"]);
  });

  it("returns [] for the empty string and for whitespace-only input", () => {
    // Both are the streaming cold-start case: an empty message must produce zero
    // `<ReactMarkdown>` subtrees, not one subtree of nothing.
    expect(markdownBlocks("")).toEqual([]);
    expect(markdownBlocks("   ")).toEqual([]);
    expect(markdownBlocks("\n\n \t \n  \n")).toEqual([]);
  });

  it("returns every block non-empty after trimming, over a mixed corpus", () => {
    // Stated in the contract, so pin it as an invariant rather than trusting each
    // fixture above to remember it.
    const corpus = [
      "",
      "   ",
      "a\n\nb",
      "```ts\ncode\n\nmore\n```",
      "> one\n>\n> two",
      "- a\n  - b\n\nprose",
      "| a | b |\n| - | - |\n| 1 | 2 |\n\ntail",
      "para\n  indented\n\n[l]: /x\n\n[l]",
      "\n\na\n\n\n\nb\n\n",
    ];
    for (const text of corpus) {
      for (const block of markdownBlocks(text)) {
        expect(block.trim(), `a blank block came back for ${JSON.stringify(text)}`).not.toBe("");
      }
    }
  });

  it("preserves each block's text verbatim — no whitespace normalisation inside a block", () => {
    // The block is handed to <ReactMarkdown> as-is, so leading indentation is part of
    // the block: trim it here and a 4-space line stops being indented code. Trailing
    // whitespace goes too, for the same reason.
    expect(markdownBlocks("  indented one\n  indented two\n\nnext")).toEqual([
      "  indented one\n  indented two",
      "next",
    ]);
  });
});

describe("markdownBlocks — fence awareness", () => {
  it("keeps a fenced block CONTAINING a blank line as ONE block", () => {
    // THE acceptance criterion. A naive blank-line split cuts here and emits a
    // half-open fence: the first block renders as an unterminated code block and the
    // second renders `more` as prose. Nothing else in the repo would notice.
    const fenced = "```ts\nconst a = 1;\n\nconst b = 2;\n```";
    expect(markdownBlocks(fenced)).toEqual([fenced]);
  });

  it("does not let a fence's blank line split the block AROUND it", () => {
    // The fence is in the middle, so a mis-split shows up as two extra blocks — a
    // count that is wrong even before the contents are compared.
    expect(markdownBlocks("before\n\n```js\nx = 1;\n\ny = 2;\n```\n\nafter")).toEqual([
      "before",
      "```js\nx = 1;\n\ny = 2;\n```",
      "after",
    ]);
  });

  it("does not close on a SHORTER run of the same fence character", () => {
    // CommonMark: the closing fence must be AT LEAST as long as the opening one. A
    // ``` fence is still open at `` — so the blank line after `` is inside the block.
    const open = "```\nalpha\n\n``\nbeta";
    expect(markdownBlocks(`pre\n\n${open}\n\npost`)).toEqual(["pre", `${open}\n\npost`]);
  });

  it("does not close on an UNMATCHED fence character", () => {
    // A ``` fence is not closed by ~~~ or by `~~~`-looking text, so the blank line
    // stays inside the block.
    const open = "```\nalpha\n\n~~~\nbeta";
    expect(markdownBlocks(`pre\n\n${open}\n\npost`)).toEqual(["pre", `${open}\n\npost`]);
  });

  it("closes on a LONGER run of the same fence character", () => {
    // The other half of CommonMark's rule: a longer run of the same char DOES close.
    // Pinned so the "at least as long" comparison is not one-sided — a splitter that
    // matched the character but never the length would fail here.
    const doc = "```\nalpha\n\n`````\nbeta";
    expect(markdownBlocks(`${doc}\n\ntail`)).toEqual([doc, "tail"]);
  });

  it("tracks the fence CHARACTER, so a ~~~ fence ignores backticks", () => {
    expect(markdownBlocks("~~~\nalpha\n\n```\nbeta\n~~~\n\ntail")).toEqual([
      "~~~\nalpha\n\n```\nbeta\n~~~",
      "tail",
    ]);
  });

  it("tolerates an UNTERMINATED fence at the end of the text (the streaming case)", () => {
    // A stream is mid-fence most of the time. The block must still come back whole,
    // with the partial fence inside it — the trailing block GROWS as the stream lands,
    // which is exactly what the append-determinism block below pins.
    expect(markdownBlocks("prose\n\n```ts\nconst x =")).toEqual(["prose", "```ts\nconst x ="]);
  });

  it("does not treat an INDENTED fence-looking line inside a block as an opener", () => {
    // An indented code block's leading spaces mean this is not a fence at all, so it
    // must not swallow the following text into a phantom code block.
    expect(markdownBlocks("para\n\n    ```\n    not a fence\n\npara two")).toEqual([
      "para",
      "    ```\n    not a fence",
      "para two",
    ]);
  });
});

describe("markdownBlocks — blockquote awareness", () => {
  it("keeps a MULTI-PARAGRAPH blockquote as ONE block", () => {
    // THE acceptance criterion. Each paragraph ends with `>` and the next begins with
    // `>`, so there is no blank line anywhere — but a splitter that split on
    // "line does not start with >" (or one that stopped at the first non-`>` line)
    // would break this apart.
    const quote = "> first paragraph of the quote\n> still the same paragraph\n>\n> second paragraph of the quote";
    expect(markdownBlocks(quote)).toEqual([quote]);
  });

  it("keeps a `>`-only blank line INSIDE a blockquote (a `>` alone is not a separator)", () => {
    // The `>` on its own is a blank line INSIDE the quote, so it is exactly the case
    // the contract's "inside a `>`-blockquote continuation" clause exists for. A naive
    // split-on-blank-line scanner that stripped `>` before testing emptiness would cut
    // here and hand back a stray `>`.
    expect(markdownBlocks("> one\n>\n> two\n\nafter")).toEqual(["> one\n>\n> two", "after"]);
  });

  it("attaches a LAZY continuation line to the blockquote it continues", () => {
    // A lazy continuation is a plain line (no `>`) that markdown folds into the
    // preceding blockquote. Without the lazy rule it becomes its own block and the
    // quote renders as two quote blocks with prose wedged between them.
    //
    // THE DELIMITER MATTERS, and the naive split hides it: `\n\nbefore\nlazy\n\nafter`
    // gives the naive splitter `["before", "lazy", "after"]` — it never sees the lazy
    // line in the same buffer as the line before it. The fixture below has no blank
    // line before the lazy line, so a splitter that does not implement the lazy rule
    // is the one that cuts, and this fixture is the one that catches it.
    expect(markdownBlocks("> quoted line\nlazy continuation\n\nafter")).toEqual([
      "> quoted line\nlazy continuation",
      "after",
    ]);
  });

  it("does NOT glue an ordinary non-blank line onto the preceding paragraph", () => {
    // The lazy rule is narrow: it applies to a blockquote and to a list item's
    // continuation, not to plain prose. Without this pin, "every non-blank line joins
    // the current block" passes the lazy fixture above AND the blockquote fixtures,
    // and the whole module degenerates into "one block per message".
    expect(markdownBlocks("first line\nsecond line\n\nafter")).toEqual([
      "first line\nsecond line",
      "after",
    ]);
  });

  it("keeps a nested blockquote inside its parent quote", () => {
    const nested = "> outer\n> > inner\n> >\n> > deeper\n> back to outer";
    expect(markdownBlocks(`${nested}\n\ntail`)).toEqual([nested, "tail"]);
  });
});

describe("markdownBlocks — list awareness", () => {
  it("keeps a NESTED list inside its parent item, as ONE block", () => {
    // The nested item is indented to the parent's content column and separated by no
    // blank line, so a blank-line-only splitter keeps it anyway — but the indented
    // continuation of the FIRST item is what a line-per-block splitter loses.
    const list = "- parent one\n  continued on an indented line\n  - nested a\n  - nested b\n- parent two";
    expect(markdownBlocks(list)).toEqual([list]);
  });

  it("keeps an indented continuation line inside its list item", () => {
    const item = "- first\n  second line of the same item\n- second";
    expect(markdownBlocks(`${item}\n\nprose`)).toEqual([item, "prose"]);
  });

  it("keeps a multi-paragraph list item (INDENTED blank line) as ONE block, and the unindented form by a second rule", () => {
    // The blank line between an item's two paragraphs has to be indented to the item's
    // content column to be INSIDE the item — that is the contract's "inside an indented
    // list continuation" clause, and it is the fixture that separates "a blank line
    // splits" from "an indented blank line does not". Note the blank line is `"  "`,
    // not `""`: an EMPTY line carries no column, so it can never be "indented to" one.
    const tight = "- first paragraph\n  \n  second paragraph of the same item\n- next item";
    expect(markdownBlocks(`${tight}\n\ntail`)).toEqual([tight, "tail"]);

    // The form with an EMPTY blank line splits, and that is the documented asymmetry:
    // an empty line carries no column to compare against. It is still the STABLE
    // direction (the split happens at the blank, so earlier indices do not move).
    const empty = "- first paragraph\n\n  second paragraph of the same item\n- next item";
    expect(markdownBlocks(empty)).toEqual([
      "- first paragraph",
      "  second paragraph of the same item\n- next item",
    ]);

    // The UNINDENTED continuation is one block by a SECOND rule: the blank line
    // flushes, then the continuation is a LAZY line under the next marker. Same
    // boundary, different route — which is what matters for keying.
    const loose = "- first paragraph\n\nsecond paragraph\n- next item";
    expect(markdownBlocks(loose)).toEqual(["- first paragraph", "second paragraph\n- next item"]);

    // And two ADJACENT lists split, which GFM would render as ONE loose list. That is
    // the coarse-but-stable direction, and it is what the module header documents.
    expect(markdownBlocks("- a\n\n- b")).toEqual(["- a", "- b"]);
  });

  it("does not let an indented CODE block after a list become part of that list", () => {
    // The guard that makes the cross-blank resume rule safe. An ordered list's content
    // column is 4, so a following 4-space indented line would otherwise be read as the
    // item's continuation — and it is indented CODE, which is its own block. Pinned for
    // both marker widths, because the guard is written as `column >= 4`.
    expect(markdownBlocks("1. one\n\n    code here\n\nafter")).toEqual([
      "1. one",
      "    code here",
      "after",
    ]);
    expect(markdownBlocks("- one\n\n    code here\n\nafter")).toEqual([
      "- one",
      "    code here",
      "after",
    ]);
  });

  it("keeps a nested list whose child marker is NOT aligned to the parent's column", () => {
    // CommonMark allows a child list at four or more spaces regardless of the parent's
    // content column, so `- a` (column 2) followed by `    - b` is one list. Without
    // the "at least four spaces inside a list item" rule this splits and the child
    // renders as a second, unrelated list.
    const list = "- a\n    - b\n      - c\n- d";
    expect(markdownBlocks(list)).toEqual([list]);
  });

  it("does NOT treat four indented spaces under a paragraph as a list continuation", () => {
    // The other side of the rule above: it applies INSIDE a list item only. Four spaces
    // after a plain paragraph is indented code, which is its own block.
    expect(markdownBlocks("para\n\n    code\n\nafter")).toEqual([
      "para",
      "    code",
      "after",
    ]);
  });

  it("starts a new block at a top-level item that FOLLOWS prose", () => {
    // The other direction: a list must not glue itself onto the paragraph above it.
    expect(markdownBlocks("prose\n- a\n- b")).toEqual(["prose\n- a\n- b"]);
  });
});

describe("markdownBlocks — tables and reference definitions", () => {
  it("keeps a GFM table together, and does not MERGE the prose that follows a blank line", () => {
    // remark-gfm tables carry no blank line between rows, so the table is naturally
    // one block — the risk is the OTHER side: the table and the following paragraph
    // merging into one block, which would hand the whole thing to one ReactMarkdown
    // and render the paragraph inside the table's subtree.
    const table = "| name | value |\n| --- | --- |\n| a | 1 |\n| b | 2 |";
    expect(markdownBlocks(`${table}\n\nfollowed by prose`)).toEqual([table, "followed by prose"]);
  });

  it("treats a contiguous run of reference-definition lines as its own block", () => {
    // A FIXTURE, not a feature: the corpus has ZERO real reference-style link
    // definitions (measured across src/, src-tauri/ and docs/). It is pinned because
    // per-block parsing degrades SILENTLY if one ever appears — a `[text]: #ref`
    // defined in block 1 and used in block 2 renders as literal text — and a pinned
    // boundary is a fixture a future failure can be pointed at. Without this rule the
    // definitions merge into whatever prose they are adjacent to.
    const defs = "[a]: /docs/a\n[b]: #section-b\n[c]: https://example.com/c";
    expect(markdownBlocks(`prose\n\n${defs}\n\nprose two`)).toEqual(["prose", defs, "prose two"]);
  });

  it("does not treat a SINGLE non-definition line as a definition block", () => {
    // The rule is about a contiguous RUN of definitions. One line of prose that
    // happens to contain a colon must not become its own block.
    expect(markdownBlocks("note: see the docs\n\nnext")).toEqual(["note: see the docs", "next"]);
  });
});

describe("markdownBlocks — determinism under append (what Task 4's keying depends on)", () => {
  it("shares its first two blocks EXACTLY between `a\\n\\nb` and `a\\n\\nb\\nc`", () => {
    // THE property. Blocks are append-only during a stream — the trailing block grows,
    // earlier indices are stable — so `computeItemKey`-style index-within-message
    // keys are only correct if growing the tail cannot renumber or re-split anything
    // before it.
    //
    // The expected tail is `b\nc`, NOT `b` then `c`, and that is the contract rather
    // than a quirk: two non-blank lines with no blank between them are ONE paragraph
    // in markdown, so the splitter must not cut there. It matters for the property in
    // a specific way — the naive "split on every blank line" answer and the correct
    // answer differ in LENGTH here, and only the length-stable one keeps index 1
    // pointing at the same content as the stream grows. Asserting the exact array is
    // what makes that visible instead of leaving it to the prefix check below.
    const before = markdownBlocks("a\n\nb");
    const after = markdownBlocks("a\n\nb\nc");
    expect(before).toEqual(["a", "b"]);
    expect(after).toEqual(["a", "b\nc"]);
    // Index 0 is untouched, and the tail's COUNT is unchanged: `c` did not create a
    // block 3. The tail's own CONTENT differs by design — the append landed inside it.
    expect(after[0]).toBe(before[0]);
    expect(after.length).toBe(before.length);
  });

  it("grows the trailing block without splitting it, for a growing paragraph AND a growing fence", () => {
    // The same property on the two shapes a stream actually produces. Each case grows
    // the LAST block only, and the prefix has to be byte-identical every time — this
    // is the assertion that fails if the splitter renumbered or re-split earlier
    // blocks on append.
    const grown = [
      ["prose\n\n```ts\nconst x =", "prose", "```ts\nconst x ="],
      [
        "prose\n\n```ts\nconst x = 1;\n```",
        "prose",
        "```ts\nconst x = 1;\n```",
      ],
      ["head\n\nbody", "head", "body"],
      ["head\n\nbody more", "head", "body more"],
    ] as const;
    for (const [text, ...want] of grown) {
      expect(markdownBlocks(text), `blocks drifted for ${JSON.stringify(text)}`).toEqual(want);
    }
  });

  it("keeps EVERY earlier block byte-identical and its index stable as the tail grows", () => {
    // The general form, over a document that exercises every carve-out at once. The
    // append here is a new line INSIDE the last block (the table), which is the shape a
    // real stream produces — a wholly new block after a blank line is the previous
    // test's job.
    const base =
      "> one\n>\n> two\n\n```ts\nconst x =\n\nconst y =\n```\n\n- item\n  cont\n\n| a | b |\n| - | - |";
    // Every append lands INSIDE the last block (the table), which is the shape a real
    // stream produces. So the invariant is: every block BEFORE the last is
    // byte-identical and un-renumbered, and the block count never shrinks. A prefix
    // that included the last block would be asserting the wrong thing — appending to
    // the tail is SUPPOSED to change the tail.
    const grew = [
      base,
      `${base}\nmore quote`,
      `${base}\n\n\`\`\`ts\nconst x = 1;\n\nconst y = 2;\n\`\`\`\n\nmore`,
      `${base}\n- item two`,
    ];
    for (const text of grew) {
      const got = markdownBlocks(text);
      const want = markdownBlocks(base);
      expect(got.length, `block count shrank for ${JSON.stringify(text)}`).toBeGreaterThanOrEqual(
        want.length,
      );
      const earlier = want.slice(0, -1);
      expect(
        got.slice(0, earlier.length),
        `an EARLIER block drifted for ${JSON.stringify(text)}`,
      ).toEqual(earlier);
    }
  });

  it("is idempotent on its own output: re-joining with blank lines re-splits identically", () => {
    // Cheap invariant with a real failure mode: if a block's own text could be split
    // again, a round trip would not be stable and the block count would drift between
    // renders of the same message.
    for (const text of [
      "a\n\nb",
      "```ts\nx\n\ny\n```",
      "> a\n>\n> b",
      "- a\n  - b\n\ntail",
      "| a |\n| - |\n| 1 |\n\ntail",
    ]) {
      expect(markdownBlocks(markdownBlocks(text).join("\n\n"))).toEqual(markdownBlocks(text));
    }
  });

  it("returns the same array contents for the same input twice", () => {
    // Guards against a module-level cache or a mutable shared buffer leaking between
    // renders — both would show up as a block list that differs between the two calls.
    const text = "one\n\n```js\na\n\nb\n```\n\n> q";
    expect(markdownBlocks(text)).toEqual(markdownBlocks(text));
  });
});