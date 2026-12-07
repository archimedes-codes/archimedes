/**
 * A PURE top-level markdown block splitter.
 *
 * ---------------------------------------------------------------------------
 * WHAT THIS IS FOR, AND WHY IT IS A STRING FUNCTION
 * ---------------------------------------------------------------------------
 *
 * Item 4 renders one `<ReactMarkdown>` per top-level block, so the transcript can
 * re-render only the block a stream is currently growing. That needs to know where a
 * block ENDS, and the answer has to come from the raw string: `react-markdown@10.1.0`
 * exports exactly `MarkdownAsync`, `MarkdownHooks`, `Markdown` (default) and
 * `defaultUrlTransform` — nine files in the package, no fragment API, no
 * `remarkFragment`, no parse-only `unified` re-export — so there is no seam that
 * splits AFTER a parse. Splitting the string before the parse is the only option, and
 * it needs no `position` offsets and no `mdast-util-*`.
 *
 * It lives in `src/lib/` because `src/lib/layerBoundary.test.ts`'s census forbids a
 * runtime import from `lib/` up into `src/store/` or `src/components/`, and a pure
 * string splitter imports neither. It is NOT a component and imports no React: the
 * rules are the kind of thing that is unreadable inside a render path and
 * untestable without one.
 *
 * ---------------------------------------------------------------------------
 * THE SPLIT RULE, STATED AS IT IS IMPLEMENTED
 * ---------------------------------------------------------------------------
 *
 * **A blank line ends a block UNLESS the blank line is inside a fenced code block,
 * inside a `>`-blockquote continuation, or inside an indented list continuation.**
 *
 * Note what is deliberately NOT in that rule: bracket depth. An earlier draft said
 * "blank lines at bracket depth 0", which is under-specified (three different bracket
 * characters to track consistently) and buys nothing here — the in-app corpus has zero
 * reference-style link definitions, so there is no `[label]: url` that a stray `(` in
 * prose could be confused with, and tracking `[`/`{`/`(` would only risk mis-handling
 * a legitimate `(` in ordinary prose.
 *
 * The three carve-outs are the whole difficulty, and each maps to one named rule
 * below. Everything else is a blank line.
 *
 * ---------------------------------------------------------------------------
 * THE STABILITY CONTRACT (what Task 4's keying actually depends on)
 * ---------------------------------------------------------------------------
 *
 * Blocks are append-only during a stream: the trailing block grows, earlier indices
 * are stable — so index-within-message is a correct key ONLY IF growing the tail cannot
 * renumber or re-split anything before it. Two properties below are what make that
 * true, and both are pinned in `markdownBlocks.test.ts`:
 *
 * 1. **The scan never renumbers.** Every decision is made from the text of the
 *    CURRENT block plus the delimiter state carried into it (fence character and
 *    length, and nothing else that depends on how many blocks came before). There is
 *    no look-ahead across a boundary and no global pass that could re-cut an earlier
 *    block.
 * 2. **A mid-construct completing does not renumber.** When a blank line appears
 *    inside a construct, the construct's own rules decide, and they do not change
 *    when LATER text arrives. The one place a stream can look "wrong" mid-flight is
 *    an unterminated fence, and it is stable anyway: the trailing block simply grows
 *    from `` ```ts\nconst x = `` to `` ```ts\nconst x = 1;\n``` `` without moving.
 *
 * Where the contract is ambiguous, the reading taken here is the one that keeps
 * earlier blocks stable when the trailing block grows: a rule that would need to know
 * about text AFTER a boundary was rejected in favour of one that only reads
 * backwards. The documented cost of that choice is listed under LIMITS.
 *
 * ---------------------------------------------------------------------------
 * LIMITS (this is not a CommonMark parser, on purpose)
 * ---------------------------------------------------------------------------
 *
 * It splits at the boundaries GFM-in-this-app actually produces. Anything it
 * mis-splits should be caught by a fixture in `markdownBlocks.test.ts`, not by a
 * spec-compliance engine. Known and accepted:
 *
 * - An indented CODE block containing a blank line splits there. An indented code
 *   block's extent is defined by the following blank line, so honouring the rule as
 *   written splits it; keeping it together would mean tracking code-block extent,
 *   which is a different feature.
 * - Two adjacent SETEXT headings (`a\n===\nb\n---`) come back as one block, because
 *   no rule fires between them. Merging is the STABLE direction — splitting would
 *   renumber on append — and GFM renders both headings inside one block correctly, so
 *   the output is right even though the boundary is coarse.
 * - Two ADJACENT LIST LISTS (`- a\n\n- b`) come back as two blocks. GFM renders them
 *   as one loose list, so this is a coarser boundary than the renderer's — but it is
 *   the stable direction, and re-joining the two blocks with a blank line before
 *   rendering (which Task 4's per-block render does not do, and which the
 *   idempotency fixture pins) reproduces the single loose list exactly.
 * - A multi-paragraph list item is one block when its blank line is INDENTED to the
 *   item's content column, and it is still one block when the blank line is EMPTY —
 *   but by a different route (the blank flushes and the continuation is then a lazy
 *   line under the next marker), so the blank line itself is dropped rather than kept
 *   inside. The boundary is the same either way, which is what keying needs. Both
 *   shapes are pinned in the test file.
 * - An indented blank line that does NOT match a list column (`"  "` under a paragraph)
 *   splits, because a blank line with no column to match is a separator. GFM would keep
 *   it as one loose paragraph; this is the coarse-but-stable direction.
 * - Reference-style link definitions are treated as their own block, but a definition
 *   defined in block 1 and USED in block 2 still degrades: per-block parsing renders
 *   the usage as literal text. Measured at zero hits across `src/`, `src-tauri/` and
 *   `docs/`, so it is a PINNED FIXTURE rather than a feature — the fixture exists so a
 *   future definition set has a boundary to be blamed on instead of silently merging
 *   into adjacent prose.
 */

/** A blank line: empty, or nothing but spaces/tabs. The delimiter for every rule. */
const BLANK_RE = /^[ \t]*$/;

/**
 * A line that could open a code fence. Up to three leading spaces (CommonMark's
 * indent limit), then a run of three or more of the same fence character. An
 * INDENTED line is not a fence, which is what keeps `` ``` `` inside an indented code
 * block from opening a phantom one.
 */
const FENCE_RE = /^ {0,3}(`{3,}|~{3,})/;

/** The closing fence: at least as many of the SAME character as the opener, and
 *  nothing else on the line but trailing spaces. Built per open, because the length
 *  comparison is the whole rule — a ``` fence is not closed by `` and a ``` fence is
 *  not closed by ~~~. */
const closingFenceFor = (char: "`" | "~", length: number): RegExp =>
  new RegExp(`^ {0,3}${char}{${length},}[ \\t]*$`);

/**
 * A `>`-blockquote continuation line: optionally indented, then `>`.
 *
 * A line that is `>` on its own IS a continuation, not a blank line — that is the
 * "a `>`-prefixed blank line stays inside the quote" case, and a splitter that
 * stripped `>` before testing emptiness would cut there and hand back a stray `>`.
 */
const QUOTE_RE = /^ {0,3}>/;

/** A blank line indented to column `n` or more — a LIST CONTINUATION, not a
 *  separator. This is what keeps a multi-paragraph list item together: the blank line
 *  between the item's two paragraphs is indented to the item's content column. */
const indentedBlankAt = (n: number): RegExp =>
  n > 0 ? new RegExp(`^ {${n},}$`) : BLANK_RE;

/** A lazy list-continuation line: not a blank line, and not something that could
 *  start a new block. `not` is the list-marker test, because a `- foo` line starts a
 *  new item and is never a lazy continuation of the item above it. */
const LAZY_LIST_CONTINUATION_RE = /^(?! {0,3}(?:[-*+]|\d{1,9}[.)])\s)/;

/** A contiguous run of `[label]: url` reference definitions.
 *
 *  The scheme is limited to what the in-app corpus can produce (`/`, `#`, `http(s)`,
 *  `mailto`) on purpose: the corpus has ZERO real definitions, so a broad grammar
 *  would only widen the set of prose lines that could be mistaken for a definition.
 *  `note: see the docs` does not match; `[a]: /docs/a` does. */
const REF_DEF_RE = /^ {0,3}\[[^\]\n]+\]:[ \t]*(?:\/|#|https?:|mailto:)/;

/**
 * The list-item marker at the start of a line: `-`, `*`, `+` or `1.` / `1)`, then a
 * space. Returns the line's content COLUMN (the column the item's text starts at), or
 * `null` when the line is not a list item.
 *
 * The column is `-` plus one space plus any run of spaces, because CommonMark makes a
 * marker followed by two or more spaces indent the content to after that run — and
 * that is exactly the column a continuation line has to reach to belong to the item.
 */
const listContentColumn = (line: string): number | null => {
  const match = /^( {0,3})([-*+]|\d{1,9}[.)])([ \t]+)(\S)/.exec(line);
  if (!match) return null;
  const [, indent, , spaces] = match;
  return indent.length + 1 + spaces.length;
};

/** True when a line starts a top-level list (so it cannot be a lazy continuation). */
const startsList = (line: string): boolean => listContentColumn(line) !== null;

/** The state a block's scan carries forward. Deliberately small: only the fence
 *  survives a boundary, because only the fence has to outlive the block it opened in
 *  (an unterminated fence at the end of a stream — see the stability contract). */
interface OpenFence {
  char: "`" | "~";
  length: number;
}

/**
 * Split a markdown string into its top-level blocks.
 *
 * Pure: no React, no DOM, no store, no clock, no randomness — the same input always
 * produces the same array, and the array's contents are derived from the text alone.
 * Blocks come back VERBATIM apart from leading/trailing blank lines and surrounding
 * blank space, because each one is handed to `<ReactMarkdown>` as-is and trimming
 * inside a block would turn an indented code line into prose.
 */
export function markdownBlocks(text: string): string[] {
  // `split("\n")` on `""` yields `[""]` — one blank line, which the flush below
  // discards. That is why `""` comes back as `[]` without a special case.
  const lines = text.split("\n");
  const blocks: string[] = [];
  /** The current block's raw lines, including the blank ones that a delimiter rule
   *  decided were inside a construct. Held as lines so nothing is re-joined twice. */
  let current: string[] = [];
  let fence: OpenFence | null = null;
  /** The content column of the list item the scan is inside, or `null` outside one.
   *  Set when a list marker opens and cleared by anything that is not a continuation. */
  let listColumn: number | null = null;
  /** The column the list item that JUST closed had. Survives a flush for exactly one
   *  line, so a blank line inside a multi-paragraph item is still recognised as one.
   *
   *  Without it the indented-blank rule cannot work: a blank line flushes, and the
   *  flush clears `listColumn` — so the indented line AFTER the blank arrives with no
   *  column to compare against and splits into its own block. That is the difference
   *  between `- a` / `` / `  b` being ONE GFM list item and TWO blocks, and it is the
   *  one piece of cross-boundary state this splitter needs. It is read at most once
   *  and cleared by every non-continuation line, so it cannot leak into a later block. */
  let pendingListColumn: number | null = null;
  /** How many lines at the tail of `current` are reference definitions, used to tell
   *  a one-line coincidence from the contiguous run the rule is about. */
  let refRun = 0;

  const flush = (): void => {
    // The list column has to be carried out even when there is NOTHING to emit: a
    // one-line block (`- a` on its own, then a blank) leaves `current` empty, and an
    // early return here would drop the column the next indented line needs to resume
    // the item. Carrying it unconditionally is what makes `- a` / `` / `  b` one item.
    pendingListColumn = listColumn;
    listColumn = null;
    refRun = 0;
    if (current.length === 0) return;
    const block = trimBlock(current);
    if (block !== null) blocks.push(block);
    current = [];
  };

  for (const line of lines) {
    // ---- 1. A code fence in progress decides everything until it closes. ---------
    if (fence) {
      current.push(line);
      if (closingFenceFor(fence.char, fence.length).test(line)) fence = null;
      continue;
    }

    // ---- 2. An OPENING fence swallows every line up to its closing one. ----------
    const opened = FENCE_RE.exec(line);
    if (opened) {
      const run = opened[1];
      fence = { char: run[0] as "`" | "~", length: run.length };
      current.push(line);
      continue;
    }

    // ---- 3. A line that RESUMES a list item across a blank line. ------------------
    //
    // The one line of context a flush may not take away, and it has to be tested
    // BEFORE the blank-line rule below, not after it: `- a` / `` / `  b` is ONE GFM
    // list item, so the blank line does not close the item and the indented line does
    // not open a block. Both halves matter — a blank line indented to the item's
    // content column is kept INSIDE the item, and the indented line after it resumes
    // the item the flush would otherwise have ended.
    //
    // The `!(pending >= 4 && indent < 4)` guard is the indented-code disambiguation:
    // an item whose own column is 4 or more (an ordered list like `1. `) must not pull
    // in a following 4-space indented code block.
    const indent = /^ */.exec(line)?.[0].length ?? 0;
    if (
      pendingListColumn !== null &&
      indent >= pendingListColumn &&
      !(pendingListColumn >= 4 && indent < 4)
    ) {
      current.push(line);
      listColumn = pendingListColumn;
      pendingListColumn = null;
      continue;
    }
    pendingListColumn = null;

    // ---- 3. A blank line: the delimiter, unless a rule says otherwise. -----------
    if (BLANK_RE.test(line)) {
      // A blank line indented to the list item's content column is INSIDE the item,
      // so it does not separate — this is the multi-paragraph list item. The pending
      // column is checked as well as the live one, because the blank that CLOSES a
      // multi-paragraph item is itself indented and has to be kept inside it.
      //
      // The lookup lives in a helper with explicit parameter types on purpose: inline,
      // `column`'s type is inferred FROM `listColumn`, which is assigned FROM the
      // lookup's result a few lines below — a circularity tsc rejects with TS7022.
      const blankColumn = indentedBlankColumn(line, listColumn, pendingListColumn);
      if (blankColumn !== null) {
        current.push(line);
        listColumn = blankColumn;
        continue;
      }
      flush();
      continue;
    }

    // ---- 4. A `>` line continues (or opens) a blockquote. ------------------------
    if (QUOTE_RE.test(line)) {
      current.push(line);
      listColumn = null;
      refRun = 0;
      continue;
    }

    // ---- 5. A reference definition starts (or extends) its own block. ------------
    if (REF_DEF_RE.test(line)) {
      // A lone definition-looking line after prose is PROSE — only a contiguous RUN of
      // them is a definition block. `refRun` counts the run and is reset by anything
      // that is not a definition, so `refRun > 0` means "this block is already a run of
      // definitions"; `fresh` means "this block has nothing but blank lines in it", so
      // the definition is allowed to START here. Together they are the whole rule.
      const fresh = current.every((l) => BLANK_RE.test(l));
      if (refRun > 0 || fresh) {
        current.push(line);
        refRun += 1;
        continue;
      }
      // Prose already in this block, so this line joins it as ordinary text.
      current.push(line);
      listColumn = null;
      continue;
    }

    // ---- 6. A list item's continuation belongs to that item. ----------------------
    //
    // THREE shapes count as "inside the item", and only the first is an indent test:
    //
    // 1. a line indented to (or past) the item's content column — the ordinary
    //    continuation, and a nested list's own markers;
    // 2. a line indented to LESS than that column but at least four spaces — a
    //    nested list whose parent marker is `- ` (content column 2) and whose child
    //    marker is `    - `. CommonMark makes that a list-in-list without any indent
    //    alignment, and it must not become a new top-level block;
    // 3. a LAZY continuation: any line that cannot start a block of its own (not a
    //    list marker, not a heading, not a fence, not a quote).
    //
    // The `listColumn !== null` guard is what makes 2 and 3 safe: they only apply
    // inside a list item, so `    four spaces of indented code` under a paragraph is
    // still its own block.
    if (listColumn !== null) {
      const insideIndent = /^ */.exec(line)?.[0].length ?? 0;
      if (insideIndent >= listColumn || insideIndent >= 4) {
        current.push(line);
        continue;
      }
      if (startsList(line)) {
        // A sibling item is still the same top-level block (a nested list stays inside
        // its parent), so re-arm the column rather than closing the block.
        listColumn = listContentColumn(line);
        current.push(line);
        continue;
      }
      if (LAZY_LIST_CONTINUATION_RE.test(line)) {
        current.push(line);
        continue;
      }
      // Anything else (a heading, a fence, a quote) ends the list.
      listColumn = null;
    }

    // ---- 7. A new list marker starts inside the current block, not a new one. ----
    // A list that FOLLOWS prose is part of the same block on purpose: markdown itself
    // reads `prose\n- a` as a paragraph followed by a lazy list, so cutting there
    // would be a boundary the renderer does not have. (Splitting it would also be the
    // unstable direction — see the stability contract.)
    const column = listContentColumn(line);
    if (column !== null) {
      listColumn = column;
      current.push(line);
      continue;
    }

    // ---- 8. Everything else joins the current block, or opens one. ---------------
    current.push(line);
  }

  flush();
  return blocks;
}

/** The list column a blank line belongs to — the live one, or the one a flush just
 *  carried out — or `null` when the line is blank at top level and therefore a real
 *  separator.
 *
 *  A helper rather than inline code because the answer feeds back into `listColumn` at
 *  the call site, and an inline `for`/`find` over the same variables makes tsc infer
 *  `column`'s type from an assignment that depends on the inference (TS7022). Explicit
 *  parameter types here break that loop. */
function indentedBlankColumn(
  line: string,
  liveColumn: number | null,
  pendingColumn: number | null,
): number | null {
  for (const column of [liveColumn, pendingColumn]) {
    if (column !== null && indentedBlankAt(column).test(line)) return column;
  }
  return null;
}

/**
 * A block's text with the surrounding blank lines removed, or `null` when nothing is
 * left.
 *
 * Only the OUTER blank lines go. Whitespace INSIDE a block is untouched, because the
 * block is handed to `<ReactMarkdown>` as-is and an indented line is meaningful there
 * (four spaces is indented code). Trailing blank lines go with the rest, so a block
 * never ends on whitespace that a later concatenation would have to clean up.
 */
function trimBlock(lines: string[]): string | null {
  let start = 0;
  let end = lines.length;
  while (start < end && BLANK_RE.test(lines[start])) start += 1;
  while (end > start && BLANK_RE.test(lines[end - 1])) end -= 1;
  if (start >= end) return null;
  return lines.slice(start, end).join("\n");
}