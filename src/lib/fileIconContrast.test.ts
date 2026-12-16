import { describe, expect, it } from "vitest";
import {
  contrast,
  cssReader,
  isResolvable,
  listPaletteSpecs,
  lumOf,
  readCssFile,
  resolveToHex,
  stripComments,
} from "./paletteTestKit";
import { paletteClass, PALETTES as REGISTRY, themeClassNames } from "./palettes";
import type { PaletteSpec } from "./paletteSpec";

/**
 * The file-type DESCRIPTOR hues must clear 3:1 against the surface they sit
 * on, in EVERY theme. They are icon glyphs (16px, non-text UI), so 3:1 is the
 * WCAG non-text minimum — but they are also the only thing distinguishing a
 * `.py` chip from a `.json` one, so a pale hue is not just a contrast failure,
 * it is the whole signal disappearing.
 *
 * This is the trap ZCode walks into: its chips are Material Icon Theme SVGs
 * with FIXED fills (`#ffca28` javascript amber), which read fine on its dark
 * surface and vanish on a white one. Our tokens are theme-overridable, so the
 * base values carry light-safe shades and each palette block carries the vivid
 * originals for ITS surface.
 *
 * Hence a TABLE, not a constant. Every `.theme-*` palette that ships a dark
 * surface of its own is a row here, because "dark" is not one background:
 * `.theme-default-dark` renders on neutral `#161616`, `.theme-dracula-dark` on the
 * purple-black `#282a36`, and a hue that clears one does not clear the other —
 * the default palette's `--color-file-css` `#7e57c2` is 3.47 on the first and
 * 2.73 on the second, which is why Dracula re-reads it. A new palette adds a row; it must
 * never be judged against someone else's surface.
 *
 * Which is also why the parser is LOUD. It used to match only bare `#rrggbb`,
 * so a descriptor written as `color-mix(…)`, `var(…)`, `rgb(…)` or an 8-digit
 * hex was silently dropped, the merged lookup fell back to the `@theme` base,
 * and the token was graded on a surface it never touches — the exact failure
 * this file exists to prevent, arriving by parser instead of by palette. Every
 * value is now parsed and RESOLVED to the opaque colour that actually paints
 * (alpha composited over the row's own surface); anything unresolvable throws
 * with the token name.
 */

/**
 * The stylesheets this file grades — EACH PALETTE'S OWN FILE, never the resolved
 * `index.css`.
 *
 * Parsing the raw text fails OPEN in two ways, both of which this file used to
 * have:
 *  - `block()` can land on a selector named in PROSE (`.dark`, `@theme` and
 *    `.theme-dracula-dark` are all discussed in comments long before any block
 *    opens), and a comment parsed as a block yields ZERO tokens — so an absence
 *    assertion passes for the wrong reason;
 *  - worse for the positive assertions, a declaration that is COMMENTED OUT
 *    still matches the token regex. Comment out `--color-file-ts: #0288d1;`
 *    inside the block's own doc-comment and the token reads as declared with
 *    the value it no longer has, so the contrast suite grades a hue that is not
 *    on screen. That is exactly the "judged against someone else's surface"
 *    failure this file exists to prevent.
 * So every text below is comment-STRIPPED before it reaches `cssReader`, which
 * is what the resolved-stylesheet read used to hand us — the strip happened on
 * the whole sheet before any block was cut. `cssReader`'s own `declared` /
 * `values` strip again defensively; feeding it stripped text makes that a no-op
 * and keeps the selector match itself out of the prose.
 *
 * WHY PER-FILE AND NOT THE RESOLVED SHEET. `readResolvedIndexCss()` inlines only
 * the `@import`s that exist, so a gate reading it cannot see a Palette whose
 * import has not landed yet: either that Palette's author gets a red shared
 * suite, or the gate skips it — and skipping makes every check here vacuous for
 * exactly the Palettes it exists to grade. `spec.cssFile` is the Palette's own
 * file, so the grading is real before the import lands. Verified equivalent on
 * today's tree: the body `block()` returns for all five selectors is
 * byte-identical whether cut from the resolved sheet or from the owning file, so
 * this is a wiring change and not a re-grade.
 */

/** Read one CSS file, comments removed first (see the block above). */
const strippedCss = (path: string) => cssReader(stripComments(readCssFile(path)));

/** The per-Palette grading rows, discovered by reading `src/lib/palettes/`. */
const SPECS = await listPaletteSpecs();

/** Look up a row by id. Throws rather than returning `undefined`: a missing row
 *  would turn every gate that reads it into a loop over nothing. */
const specFor = (id: string): PaletteSpec => {
  const found = SPECS.find((spec) => spec.id === id);
  if (!found) throw new Error(`no spec row for "${id}" in src/lib/palettes/`);
  return found;
};

/** The Default palette's row — the one that owns the shared `@theme` / `.dark`
 *  base layers every palette's `var()` hops resolve against. */
const DEFAULT_SPEC = specFor("default");

/** Pin that the strip really is doing work — a no-op regex would silently put the
 * fail-open behaviour back. Retargeted from the resolved sheet to the files this
 * file actually grades, which is the stronger version of the same guard: it is
 * now per-graded-file rather than one fact about an assembled sheet. */
for (const [label, path] of [
  ["the base layers", DEFAULT_SPEC.baseCssFile],
  ...SPECS.map((spec) => [spec.id, spec.cssFile] as const),
]) {
  if (!/\/\*[\s\S]*?\*\//.test(readCssFile(path))) {
    throw new Error(
      `${path} (${label}) has no comments: the comment-strip guard is vacuous`,
    );
  }
}

/**
 * Extract a rule's body by COUNTING BRACE DEPTH, selector ANCHORED AT LINE
 * START. The `\n}` heuristic this file used to use truncates at the first
 * nested block, and a bare `/\.theme-x/` can land on a prose mention of the
 * selector in the stylesheet's comments — both silently shrink the set of
 * tokens that were actually looked at. (Comments are already gone from every
 * text handed to `cssReader` here, so the second trap cannot fire.)
 */
const BLOCK = (path: string, selector: RegExp) =>
  strippedCss(path).block(selector);

/** `paletteClass()` answers with the BARE class (`theme-dracula-dark`) while every
 *  selector this file matches — and every test title it prints — carries the
 *  leading dot. One helper so the two spellings cannot drift. */
const selectorFor = (className: string): string => `.${className}`;

const escapeRegExp = (value: string): string =>
  value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** A palette selector as the anchored, line-start regex `block()` needs. Escaped
 *  rather than interpolated raw, so a class name can never be read as a pattern. */
const selectorRegExp = (selector: string): RegExp =>
  new RegExp(`^${escapeRegExp(selector)}\\s*\\{`, "m");

/**
 * Every `--color-file-*` declaration in a block, as `name -> raw value`.
 *
 * This parser used to be `/--color-(file-[a-z-]+):\s*(#[0-9a-f]{6})/g`, i.e. it
 * SILENTLY DROPPED any value that was not a bare 6-digit hex. A descriptor
 * written as `color-mix(…)`, `var(…)`, `rgb(…)` or an 8-digit hex therefore
 * vanished from the map, the merged lookup fell back to the `@theme` base, and
 * the descriptor was graded against a surface it does not sit on — precisely the
 * failure this file's doc-comment says it exists to prevent. Setting
 * `--color-file-ts` to a `color-mix(…)` passed all 128 tests.
 *
 * So: parse EVERY value, and RESOLVE it at the point of use against the surface
 * it is being judged on. Anything this file cannot resolve throws with the token
 * name — an unresolvable declaration must never read as "passed". Skipping is
 * only allowed for the ROLE CHIPS listed in `ROLE_CHIPS`, by name.
 */
const tokens = (body: string): Record<string, string> =>
  Object.fromEntries(
    [...body.matchAll(/--color-(file-[a-z0-9-]+)\s*:\s*([^;]+);/g)].map((m) => [
      m[1]!,
      m[2]!.trim(),
    ]),
  );

/** The file-ROW role chips (an identity colour, not a file-type descriptor).
 *  They are NOT contrast-tested. `file-node` and `file-node-hover` are translucent
 *  alpha FILLS (reason 2, which covers those two and no third token);
 *  `file-node-foreground` is an OPAQUE foreground token, excluded on its own grounds
 *  (reason 1). Naming them here is what keeps "not tested" a decision rather than a
 *  parse accident — a renamed descriptor would otherwise slip in via this exclusion or,
 *  before
 *  this change, via the hex-only regex.
 *
 *  HOW MANY DESCRIPTOR CONSUMERS THERE ACTUALLY ARE, since the exclusion list
 *  is only correct if the consumer census is. Grepped from the tree: exactly TWO
 *  components paint a raw `--color-file-*` descriptor — the code-block header
 *  (`AgentMarkdown.tsx`, glyph + language label, on `bg-panel`) and `FileChip`
 *  (glyph, on the transcript column). `FileChip` has five call sites
 *  (`ChangesGroupCard` ×3, `ToolCallCardHeader`, `ToolCallCard`), which is
 *  probably where a count like "7 consumers" comes from, but they are two
 *  renderers. There is also no raw descriptor on `bg-card`, `bg-input` or a
 *  `bg-panel` worktree chip: the header moved off `bg-card` for exactly the
 *  reason this file documents. If a new raw-descriptor site is added on a
 *  surface not in `DARK_SURFACES`, the `forbidden` rows below are where it fails.
 *
 *  THE THREE EXCLUDED CHIPS, AND WHY THE EXCLUSION IS CORRECT EVEN THOUGH THEY
 *  ARE RENDERED. The claim this replaces was that they had no consumers whatsoever,
 *  and that was FALSE: `src/components/chat/InlineMentionText.tsx` renders both of
 *  them on two live paths — `:21` (`bg-file-node` + `text-file-node-foreground`,
 *  the `mode="overlay"` composer chip) and `:50` (the `mode="bubble"` chip) —
 *  reached from `ComposerRow.tsx:231` and `MessageBubble.tsx:366`. The exclusion
 *  stands anyway, on three measured reasons the old sentence did not give:
 *
 *  1. `file-node-foreground` is a FOREGROUND token, not a glyph hue, and NO gate
 *     grades its contrast today: it is absent from `GRADED_TEXT_TOKENS`
 *     (`paletteTestKit.ts:510-518`) and named in `paletteCompleteness.test.ts`'s
 *     `INHERITED` census (`:525`), which grades COMPLETENESS, not contrast. Adding
 *     it to a 3:1 glyph table would be a category error — a text token measured
 *     against a non-text floor.
 *  2. `file-node` AND `file-node-hover` are TRANSLUCENT in every block, so they are
 *     alpha FILLS rather than hues: `color-mix(in oklab, … transparent)` at
 *     `theme.css:228-229` (`@theme`) and `:429-430` (`.dark`), `rgba(26, 112, 184,
 *     0.1 / 0.16)` at `theme.css:611-612` (`.theme-default-light`) and
 *     `rgba(112, 174, 224, 0.16 / 0.22)` at `theme.css:773-774`
 *     (`.theme-default-dark`). ADR 0105 refuses alpha on a SURFACE, so the resolver
 *     cannot compare a
 *     translucent fill as an opaque colour — asking it to would make it throw on a
 *     chip the app really renders. The `-foreground` sibling is NOT in this reason
 *     and is excluded by reason 1 instead: every `--color-file-node-foreground`
 *     declaration in the tree is OPAQUE — `theme.css:230` (`@theme`) =
 *     `var(--color-sky-600)`, `:431` (`.dark`) = `var(--color-sky-300)`,
 *     `:613` (`.theme-default-light`) = `#1a70b8`, `:775` (`.theme-default-dark`) =
 *     `#8fc5ef`, and the fifth, `src/test/fixtures/palettes/wave3probe.css:171`
 *     (`.theme-wave3probe-dark`, a TEST FIXTURE no component imports and no app run
 *     paints) = `#8fc5ef` — so nothing about its value makes it ungradeable, and the
 *     fill argument above must not be stretched over it.
 *  3. Every Palette INHERITS all three (they are named in `inheritedFromDefault`
 *     in 12 of the 13 spec rows), so the only light readings in play are `@theme`'s
 *     and `.theme-default-light:611-613`'s — and neither is a graded plane.
 *
 *  So they are excluded because they are role chips BY CONTRACT and ungradeable BY
 *  VALUE, not because nobody renders them. */
const ROLE_CHIPS = ["file-node", "file-node-hover", "file-node-foreground"];

/** EVERY `--color-*` in a block, comments stripped so a doc-comment that QUOTES
 *  a value cannot be mistaken for a declaration. `tokens` above deliberately
 *  sees only `file-*` (its whole job is to make a descriptor impossible to miss);
 *  surface rows need the rest, and giving them the descriptor-only parser is how
 *  a surface would silently read as undeclared. */
const blockTokens = (body: string): Record<string, string> =>
  Object.fromEntries(
    [...body
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .matchAll(/--([a-z][a-z0-9-]*)\s*:\s*([^;]+);/g)]
      .map((m) => [m[1]!, m[2]!.trim()]),
  );

/**
 * THE COLOUR MATHS AND THE RESOLVER COME FROM THE KIT, and that is a fix and not
 * only a de-duplication. This file used to carry its own `parseHex`, `toHex`,
 * `over`, `relLum` (the kit calls it `lumOf`), `contrast` and `resolveToHex` —
 * five helpers the kit already exports, copied before the kit's own resolver was
 * merged (`paletteTestKit.ts`'s header, decision 7). The local copy still carried
 * a live bug the merge fixed: on an 8-digit hex it called `parseHex(hex8[1]!)`
 * with the `#` off, and `parseHex` slices at 1, so it silently dropped the TOP
 * NIBBLE (`#ff0000` read as `#0f0000`). Nothing in today's sheets trips it — no
 * descriptor is an 8-digit hex — which is precisely why the duplicated copy had to
 * go: a bug that only fires on the next palette to publish one is invisible for as
 * long as nobody looks. `paletteCompleteness.test.ts:4-17` is the precedent for
 * the import; `contrast` and `resolveToHex` below are the kit's, and the kit's own
 * mutation test in `paletteTestKit.test.ts` grades them.
 */

/** Every palette block that ships a dark surface, with every surface in that
 *  palette a DESCRIPTOR could plausibly land on. `@theme` itself is not a row:
 *  with no class on `<html>` the descriptors read the light-safe bases below.
 *
 *  WHY A LIST OF SURFACES AND NOT ONE `bg` PER PALETTE. The original table had
 *  exactly one row per palette (`--color-background`), and that is precisely why
 *  it stayed green while the code-block header — a `bg-card` band — put 7 of the
 *  25 descriptors below the 3:1 floor under Dracula (`file-ts`/`file-py` 2.50,
 *  `file-html` 2.55, `file-sass`/`file-graphql` 2.57, `file-java` 2.62,
 *  `file-php` 2.63). A glyph is legible or it is not, and which surface it sits
 *  on is the other half of the question; grading only the page could not see a
 *  header that had moved up the elevation ladder. So a palette adds a ROW per
 *  SURFACE it paints a descriptor on (`kind: "rendered"`) and one per surface it
 *  must never paint a descriptor on (`kind: "forbidden"` — see below).
 *
 *  SURFACES ARE NAMED BY TOKEN, NOT BY HEX, and that is the whole point of
 *  `surfaceHex` below. An earlier revision hardcoded the hexes, and it drifted
 *  twice: it stayed green while the island layout moved `--color-panel` from
 *  `#343746` to `#21222c` (the row went on grading a surface `bg-panel` had
 *  stopped painting), and before that it described the transcript column as a
 *  33% mix when the mix had already become a literal step. A palette that moves
 *  a surface must move the test with it, so the token is the source of truth
 *  and a hex appears only as the resolved reading of a derived token.
 *
 *  `rendered` = a descriptor really does ride this surface today, so EVERY
 *  descriptor must clear 3:1 there. Where they live: the SLAB (`FileChip` inside
 *  a transcript row — `TRANSCRIPT_ROW` carries no background, so the chip shows
 *  the column behind it, which is `bg-chat`), the chrome page, and
 *  `bg-panel` (the code-block header, the `bg-panel` tool/subagent cards).
 *  WHICH ROW BINDS DEPENDS ON THE PALETTE, which is why all three are listed
 *  rather than the one that happens to be worst today: under Dracula the SLAB is
 *  now the brightest rendered surface (`#343746`, worst `file-py` 3.06) because
 *  `--color-panel` recessed to `#21222c` (worst 4.09). Before the island layout
 *  it was the panel at `#343746` — the same number on a different token, which
 *  is a good illustration of why the token, not the number, belongs in the table.
 *
 *  `forbidden` = a surface the descriptors CANNOT clear, pinned so that "the
 *  hues do not work there" is a fact in the file rather than an accident.
 *  Nothing may be allow-listed onto these surfaces: the hues are IDENTITY
 *  colours that a palette must not re-hue (the `--color-file-*` rule in
 *  `CONTEXT.md`), so when a surface is too bright for them the SURFACE moves.
 *  That is exactly the fix the code-block header took (`bg-card` → `bg-panel`),
 *  and this list is what makes the reverse move fail loudly. */
/** The baseline surfaces: every dark reading's page, slab and column are planes a
 *  descriptor really does ride (`FileChip` on the slab, the code-block header on
 *  `bg-panel`), and its raised `card` is the plane they must NOT be dropped onto.
 *  Applied to EVERY dark reading, so a Palette that ships one is graded on day
 *  one without anyone remembering to add a row — which is the whole defect this
 *  table used to encode (a hardcoded two-entry list graded exactly two Palettes,
 *  so a third bought no contrast grading at all).
 *
 *  A palette that needs MORE than the baseline says so in `EXTRA_SURFACES` below;
 *  it cannot subtract from the baseline, because "this palette paints a descriptor
 *  on fewer planes" is not a claim this file can accept without measuring it. */
const BASELINE_SURFACES = [
  { kind: "rendered", label: "background", token: "color-background" },
  // The slab. Neither this nor the page is HARDCODED to a hex: the default
  // palette's slab is a `color-mix()` over its own page and is resolved by the
  // same machinery that resolves the descriptors. (An earlier comment here
  // claimed the composite was `#222222`; the actual reading is `#232323` — one
  // off on every channel, which is precisely the recalled-not-measured number
  // this file keeps having to take back, and why nothing below hardcodes one.)
  { kind: "rendered", label: "chat", token: "color-chat" },
  { kind: "rendered", label: "panel", token: "color-panel" },
  { kind: "forbidden", label: "card", token: "color-card" },
] as const;

/** Surfaces BEYOND the baseline, per palette, by class selector. Dracula's is the
 *  Selection state — the brightest plane in the palette and therefore the worst
 *  one for a dark-ish identity hue. Nothing may be allow-listed onto a `forbidden`
 *  surface: the hues are IDENTITY colours a palette must not re-hue (the
 *  `--color-file-*` rule in `CONTEXT.md`), so when a surface is too bright for
 *  them the SURFACE moves — which is exactly the fix the code-block header took
 *  (`bg-card` → `bg-panel`), and this list is what makes the reverse move fail. */
const EXTRA_SURFACES: Record<string, ReadonlyArray<{ kind: string; label: string; token: string }>> = {
  // Dracula's Selection state, and the BINDING ROW for the palette: the slab is
  // its brightest rendered surface (`file-py` 3.69 against a floor of 3.0) because
  // `--color-panel` recessed below it to `#191a21` — roughly half a point of
  // headroom, the tightest rendered surface in the app. `card` and `secondary` are
  // the SAME `#343746` here, so the baseline's `card` row also covers a
  // `bg-secondary` badge.
  ".theme-dracula-dark": [{ kind: "forbidden", label: "selection", token: "color-card-selected" }],
};

/**
 * Every palette block that ships a DARK reading, with every surface in that
 * palette a descriptor could plausibly land on. DERIVED FROM THE REGISTRY.
 *
 * `@theme` is not a row and never was: with no class on `<html>` the descriptors
 * read the light-safe bases, which the LIGHT half further down grades. A LIGHT
 * reading is likewise not a row — this table is the dark set, and each light
 * reading gets its own row in `LIGHT_ROWS` — so the derivation filters the
 * registry's readings to `dark` rather than taking all of them.
 *
 * "Dark" is not one background: `.theme-default-dark` renders on neutral
 * `#161616`, `.theme-dracula-dark` on the purple-black `#21222c`, and a hue that
 * clears one does not clear the other — the default palette's `--color-file-css`
 * `#7e57c2` is 3.47 on the first and 2.73 on Dracula's SLAB `#282a36` — it
 * clears this palette's page `#21222c` at 3.03, so the slab is the surface that
 * decides, and that is why Dracula re-reads it. (Before ADR 0027's one-step-down
 * amendment the page WAS `#282a36`, and this sentence correctly said "on the
 * page"; the amendment moved the page and left the sentence behind.) So a
 * palette adds a ROW per SURFACE it paints a descriptor on and
 * is never judged against someone else's.
 *
 * SURFACES ARE NAMED BY TOKEN, NOT BY HEX, and that is the whole point of the
 * `hex` resolution below. An earlier revision hardcoded the hexes, and it drifted
 * twice: it stayed green while the island layout moved `--color-panel` from
 * `#343746` to `#21222c` (the row went on grading a surface `bg-panel` had
 * stopped painting), and before that it described the transcript column as a
 * 33% mix when the mix had already become a literal step. A palette that moves a
 * surface must move the test with it, so the token is the source of truth and a
 * hex appears only as the resolved reading of a derived token.
 */
const DARK_SURFACES = REGISTRY.filter((palette) =>
  palette.modes.includes("dark"),
).map((palette) => {
  const name = selectorFor(paletteClass(palette.id, "dark"));
  const spec = specFor(palette.id);
  return {
    name,
    /** The file that declares this reading's block — read directly, never via the
     *  resolved sheet, for the reason stated at the top of this file. */
    cssFile: spec.cssFile,
    surfaces: [
      ...BASELINE_SURFACES,
      ...(EXTRA_SURFACES[name] ?? []),
    ].map((surface) => ({ ...surface })),
  };
});

const BASE = tokens(BLOCK(DEFAULT_SPEC.baseCssFile, /^@theme\s*\{/m));

/** Every token of the `@theme` base, prefixed-keyed so `resolveToHex`'s `var()`
 *  hop can find a target (it looks up `color-<name>`, while `tokens` above keys
 *  descriptors bare because descriptors never use `var()`). */
const THEME_ALL = blockTokens(BLOCK(DEFAULT_SPEC.baseCssFile, /^@theme\s*\{/m));

/** The token cascade of ONE stylesheet block over the `@theme` base — the map the
 *  browser resolves for `<html class="… theme-…">`, i.e. every ancestor layer's
 *  declaration with the nearest one winning. Used by BOTH halves of this file,
 *  which is the point: the dark and the light readings must not be able to disagree
 *  about what a `var()` hop resolves to. */
const cascadeFor = (cssFile: string, selector: RegExp): Record<string, string> => ({
  ...THEME_ALL,
  ...blockTokens(BLOCK(cssFile, selector)),
});

/**
 * Resolve one SURFACE TOKEN to the colour it actually paints, on the reading's
 * own `--color-background` (`page` — the plane the slab sits on in the DOM). A
 * literal hex is its own answer; a derived token (`color-mix(…)`, a `var()`
 * alias) is composited over that page by the same resolver that reduces a
 * descriptor, so a surface and a descriptor go through ONE model of compositing —
 * two models is how a table starts agreeing with itself and not with the browser.
 * Throws rather than falling back: a surface row must name a token that exists, and
 * a resolver that quietly answered `@theme`'s base would grade every descriptor
 * against the wrong surface and still go green.
 */
const surfaceHexOf = (
  who: string,
  all: Record<string, string>,
  token: string,
): string => {
  const raw = all[token];
  if (raw === undefined) {
    throw new Error(
      `--${token} is not declared in ${who} or @theme: a surface row must name a token that really exists`,
    );
  }
  const page = all["color-background"];
  if (page === undefined) {
    throw new Error(`${who} declares no --color-background: cannot composite its derived surfaces`);
  }
  return resolveToHex(token, raw, all, page);
};

const PALETTES = DARK_SURFACES.map((s) => {
  const overrides = tokens(BLOCK(s.cssFile, selectorRegExp(s.name)));
  /** The block's FULL token set over the `@theme` base — the cascade the browser
   *  actually resolves for `<html class="dark theme-…">`. */
  const all = cascadeFor(s.cssFile, selectorRegExp(s.name));
  return {
    ...s,
    overrides,
    surfaces: s.surfaces.map((surface) => ({
      ...surface,
      hex: surfaceHexOf(s.name, all, surface.token),
    })),
  };
});

/**
 * THE TWO PLANES a light reading puts an identity hue on, named by TOKEN for the
 * same reason the dark table's are: a Palette that moves a surface must move the
 * gate with it, and a hardcoded hex is what let the light half stay green while two
 * Palettes' glyph planes sat on a 0-of-25 step.
 *
 * `--color-chat` — the transcript column. `FileChip` paints a descriptor glyph and
 * **no background of its own**, so the chip shows the column behind it
 * (`ChatStream.tsx:882,930` wear `bg-chat`), and the column is the plane the hue is
 * graded on. Every one of those sites is a className literal with ZERO palette
 * conditionals, so a light Palette's column is painted for real.
 *
 * `--color-panel` — the code-block header, the one place a descriptor rides a
 * *recessed* plane: `AgentMarkdown.tsx:251` paints the header band and carries both
 * the glyph and its language label, and the same plane carries `CodemodeCard.tsx:175`,
 * `DiffBlock.tsx:149,152` and `ToolCallCard.tsx:99`.
 *
 * WHY `--color-background` IS **NOT** HERE, and why that omission is a DECISION
 * rather than a hole (D-7). The page IS painted — seven `bg-background` sites, so
 * nothing about it is dead CSS — but **no descriptor glyph ever lands on it**: every
 * one of those sites wears a text token (`text-foreground-subtle`,
 * `text-destructive`), and `grep -c 'text-file-'` is 0 in all five files
 * (`settings/AgentCard.tsx:393`, `tasks/TaskColumn.tsx:80`,
 * `workflows/WorkflowNodes.tsx:192`, `SessionConfigSelect.tsx:320,402`,
 * `TaskCard.tsx:45,393` — the last at the repo root, not under `tasks/`). So the
 * page is graded as TEXT at the 4.5 floors the text gates own and is NOT a 3:1 glyph
 * plane; gating it would grade a hue/surface pairing nothing renders, and a red row
 * there would be a demand to re-hue an identity colour the Identity-color rule
 * forbids a Palette from re-hueing. "No paint site" would be the WRONG sentence for
 * this — the paint sites are the whole reason the omission is worth writing down.
 *
 * WHY THE PAGE'S OWN SURFACE IS STILL STATED, ONCE, BELOW. The classless `@theme`
 * block is the light-safe base every light reading resolves THROUGH and what the 25
 * descriptors read when no `.theme-*-light` class is present, but its SURFACES are
 * not resolvable here: `--color-background` is `var(--color-neutral-50)`, an
 * `oklch()` alias, and the resolver throws on it (as it must — guessing is how a hue
 * gets graded on a surface it never paints). That refusal is why the light half used
 * to carry a hardcoded `#f8f8f8` stand-in, and why `@theme` is not a ROW: a row whose
 * surface cannot be measured is a row this gate cannot grade. The one assertion left
 * on the classless base is graded on `LIGHT_PAGE`'s own page, resolved by token, and
 * the assertion beside it grades the alias chain end to end.
 */
/**
 * THE READING THE CLASSLESS BASE'S LIGHT PAGE IS TAKEN FROM.
 *
 * `@theme` states its page as `var(--color-neutral-50)`, and the neutral ramp is
 * declared by Tailwind's own preflight (`--color-neutral-50: oklch(98.5% 0 none)`) in
 * NO sheet this file reads — so the kit's resolver refuses the raw value, correctly:
 * guessing is how a hue gets graded on a surface it never paints. That refusal is
 * exactly why the light half used to carry a `#f8f8f8` stand-in, and why every Palette
 * was graded against default light's page.
 *
 * The stand-in is gone from every PALETTE row: each light reading's planes are derived
 * by token in `LIGHT_ROWS`, off that Palette's own block. What is left here is the ONE
 * claim about the classless block, and it is taken from the reading a classless
 * document renders under — `.theme-default-light`, whose page is a literal the resolver
 * CAN read. The assertion beside it grades the whole alias chain (the hop, the token,
 * the refusal, and the resulting hex), so if any link changes this fails and points at
 * itself instead of the gate silently re-basing onto a different page.
 */
const LIGHT_PAGE = ".theme-default-light";

/** `LIGHT_PAGE`'s page, read out of the stylesheet and resolved by token — never
 *  remembered as a literal. */
const THEME_PAGE_HEX = (() => {
  const all = blockTokens(BLOCK(DEFAULT_SPEC.baseCssFile, selectorRegExp(LIGHT_PAGE)));
  const raw = all["color-background"];
  if (raw === undefined) {
    throw new Error(
      `${LIGHT_PAGE} declares no --color-background: LIGHT_PAGE names a reading that has no page`,
    );
  }
  return resolveToHex("color-background", raw, all, raw);
})();

/** THE GRADED LIGHT PLANES, by token. Two, and the reason `--color-background` is
 *  not one of them is recorded immediately above (`LIGHT_PAGE`'s docblock, D-7): it
 *  is painted by seven sites but carries no identity hue. Named by token, never by
 *  hex, so a Palette that moves a plane moves this gate with it. */
const LIGHT_BASELINE_SURFACES = [
  { label: "chat", token: "color-chat" },
  { label: "panel", token: "color-panel" },
] as const;

/**
 * THE LIGHT HALF'S TABLE: one row per light READING the registry ships, each with
 * its own declared light block's resolved planes and its own descriptor readings.
 * DERIVED FROM THE REGISTRY over `palette.modes.includes("light")`, resolved BY
 * TOKEN through the same `cascadeFor` / `surfaceHexOf` / `resolveToHex` machinery
 * the dark rows use — so a Palette cannot buy an ungraded light reading, and a hue
 * can never again be judged against a surface that belongs to someone else.
 *
 * WHY THIS EXISTS AT ALL. The light half was ONE constant: a hardcoded
 * `#f8f8f8` — `.theme-default-light`'s `--color-background` — and every Palette ran
 * the identical 25 assertions against that one hex. `@theme`'s light-safe readings
 * were chosen for exactly that page, so the half was unfailable by construction:
 * 0 of 25, worst 3.4100, forever, for every Palette. Measured against each
 * Palette's OWN planes it was not: Latte's `--color-panel` (Crust `#dce0e8`)
 * rejected 19 of 25 at 2.7369 and Lotus's `--color-chat` (`#e5ddb0`) and
 * `--color-panel` (`#d5cea3`) rejected 19 and 20 at 2.6387 and 2.2741. Two Palettes
 * shipped glyph planes no light reading had ever been graded on, which is the defect
 * `LIGHT_ROWS` closes — and it is why `--color-chat` and `--color-panel` are graded
 * and the page is not (`LIGHT_BASELINE_SURFACES`, above).
 *
 * The descriptor readings are `@theme`'s base overlaid with whatever the light block
 * itself declares. Five of the seven light readings declare NONE of the 25 (they are
 * named in `inheritedFromDefault`), so for them `merged` is `@theme`'s set — which
 * is the truth, not a shortcut: a light reading that states no hue IS reading
 * `@theme`'s hues. (Measured per row: `.theme-default-light` states 3 and
 * `.theme-everforest-light` states none of the 25; the other four state none.)
 */
const LIGHT_ROWS = REGISTRY.filter((palette) =>
  palette.modes.includes("light"),
).map((palette) => {
  const name = selectorFor(paletteClass(palette.id, "light"));
  const spec = specFor(palette.id);
  const all = cascadeFor(spec.cssFile, selectorRegExp(name));
  return {
    name,
    /** The file that declares this reading's block — read directly, never via the
     *  resolved sheet, for the reason stated at the top of this file. */
    cssFile: spec.cssFile,
    /** `@theme`'s light-safe descriptors overlaid with this block's own, if it
     *  states any. */
    merged: { ...BASE, ...tokens(BLOCK(spec.cssFile, selectorRegExp(name))) },
    surfaces: LIGHT_BASELINE_SURFACES.map((surface) => ({
      ...surface,
      hex: surfaceHexOf(name, all, surface.token),
    })),
  };
});

/** The descriptor → ratio failures that are ACCEPTED on a `forbidden` surface,
 *  as `"<palette> <surface>: <descriptor> (<hex>) <ratio>"`. Pinned as an exact
 *  set: an entry that stops being true (the hue moved, or the surface moved) is
 *  a stale exemption and fails, and a NEW failure on a forbidden surface is the
 *  signal that a descriptor has been put somewhere it cannot be read.
 *
 *  These are not "skipped" — every one is measured, listed and explained. They
 *  are the reason the code-block header sits on `bg-panel` rather than `bg-card`. */
/**
 * THE DARK READINGS' PINNED SURFACE READINGS, in registry order. Hoisted out of
 * the assertion that reads it so the LIGHT pin below can sit beside it: the two
 * tables are the same kind of check on the same machinery, and a reader should be
 * able to see both halves' resolved planes in one place.
 *
 * These are a check on the MACHINERY, not a second source of truth for a palette —
 * they are expected to need updating whenever a surface deliberately moves.
 */
const DARK_SURFACE_READINGS = [
  // default dark
  ".theme-default-dark background = #161616",
  // The interesting one: a `color-mix()` RESOLVED over the page, not read
  // off the block. `#2b2b2b` at 60% over `#161616` is `#232323` — the
  // `#222222` a previous comment here asserted was off by one on every
  // channel, which is why nothing in this file hardcodes a composite.
  ".theme-default-dark chat = #232323",
  ".theme-default-dark panel = #202020",
  ".theme-default-dark card = #2b2b2b",
  // Dracula: the island scheme, one step down (amendment to ADR 0027). The
  // slab is the literal Background step and the panel sits BELOW it, which
  // is what makes a borderless card inside the slab visible.
  ".theme-dracula-dark background = #21222c",
  ".theme-dracula-dark chat = #282a36",
  ".theme-dracula-dark panel = #191a21",
  ".theme-dracula-dark card = #343746",
  ".theme-dracula-dark selection = #424450",
  // Everforest: the `hard` reading (see `src/lib/palettes/everforest.ts` for
  // why `hard` and not the spec's default `medium`). The page is `bg_dim`, the
  // slab `bg1`, the recessed panel `bg0` — and the card is the SAME `#2e383c`
  // as the slab, the designed collapse ADR 0096 records for default-dark. That
  // equality is what this gate's pill rule exists to survive: the pill compares
  // against `card` AND `panel`, and the page `#1e2326` differs from both.
  ".theme-everforest-dark background = #1e2326",
  ".theme-everforest-dark chat = #2e383c",
  ".theme-everforest-dark panel = #272e33",
  ".theme-everforest-dark card = #2e383c",
  // Catppuccin Mocha: the flavour's own four-step ladder, and the one reading
  // whose card is BRIGHTER than its chat slab (`surface0` is the raised step
  // above `base`, while the slab is `mantle` — the page sits between the two).
  ".theme-catppuccin-dark background = #181825",
  ".theme-catppuccin-dark chat = #1e1e2e",
  ".theme-catppuccin-dark panel = #11111b",
  ".theme-catppuccin-dark card = #313244",
  // Ayu: `sunk < base < lift < over`, so the ladder is monotonic and every one
  // of the four rungs is a distinct plane — the cleanest case in the file. The
  // page `#0d1017` is `surface.base`, which is also what Shiki's `ayu-dark`
  // emits as its `bg`, so code paper and page agree here by construction.
  ".theme-ayu-dark background = #0d1017",
  ".theme-ayu-dark chat = #10141c",
  ".theme-ayu-dark panel = #010102",
  ".theme-ayu-dark card = #141821",
  // Rosé Pine `main`: the tightest ladder of the set (a 12-role scheme spread
  // over four planes), and the only one whose four steps are all within
  // `#19`–`#26` of black — so the pill rule has the least room to separate in.
  ".theme-rose-pine-dark background = #191724",
  ".theme-rose-pine-dark chat = #21202e",
  ".theme-rose-pine-dark panel = #1f1d2e",
  ".theme-rose-pine-dark card = #26233a",
  // Kanagawa wave: `sumiInk1` page, `sumiInk2` slab, `sumiInk0` panel and
  // `sumiInk4` card — the four rungs `themes.lua` actually maps, not the five
  // the README's table publishes (see `src/lib/palettes/kanagawa.ts`).
  ".theme-kanagawa-dark background = #181820",
  ".theme-kanagawa-dark chat = #1f1f28",
  ".theme-kanagawa-dark panel = #16161d",
  ".theme-kanagawa-dark card = #363646",
  // Material Expressive dark: the M3 neutral ramp's four rungs — surface dim
  // (`#181620`), the chat slab (`#211f2b`), the deepest panel (`#111017`) and the
  // raised surface-dim card (`#302d3e`).
  ".theme-material-expressive-dark background = #181620",
  ".theme-material-expressive-dark chat = #211f2b",
  ".theme-material-expressive-dark panel = #111017",
  ".theme-material-expressive-dark card = #302d3e",
];

/** THE LIGHT READINGS' PINNED SURFACE READINGS, in registry order — the same
 *  machinery check as `DARK_SURFACE_READINGS`, on the table that replaced the
 *  one hardcoded light page. Expected to move when a Palette deliberately moves a
 *  glyph plane, which Latte's `--color-panel` and Lotus's `--color-chat` and
 *  `--color-panel` all did (see `LIGHT_ROWS`). */
const LIGHT_SURFACE_READINGS = [
  ".theme-default-light chat = #f8f8f8",
  ".theme-default-light panel = #ffffff",
  ".theme-everforest-light chat = #f4f0d9",
  ".theme-everforest-light panel = #fdf6e3",
  // Latte: the slab is `Base` (0 of 25) and the panel was Crust — 19 of 25, and
  // the code-block header rides it. Both are on the plateau now.
  ".theme-catppuccin-light chat = #eff1f5",
  ".theme-catppuccin-light panel = #eff1f5",
  ".theme-ayu-light chat = #fafafa",
  ".theme-ayu-light panel = #ebeef0",
  ".theme-rose-pine-light chat = #f4ede8",
  ".theme-rose-pine-light panel = #fffaf3",
  // Lotus: the slab was `lotusWhite0` (19 of 25) and the panel `lotusWhite1`
  // (20 of 25). Both collapse onto the plateau `lotusWhite3`, which is what its
  // own `--color-card` already reads.
  ".theme-kanagawa-light chat = #f2ecbc",
  ".theme-kanagawa-light panel = #f2ecbc",
  // Material Expressive light: the M3 light neutral ramp — the near-white chat
  // (`#fef7ff`) and the surface-tinted panel (`#f3edf8`).
  ".theme-material-expressive-light chat = #fef7ff",
  ".theme-material-expressive-light panel = #f3edf8",
];

const FORBIDDEN_SURFACE_FAILURES = [
  // Default dark's card. One descriptor only, and it is the hue that block
  // itself re-reads for the page (`#7e57c2`, 3.47 on `#161616`, 3.13 on the panel).
  ".theme-default-dark card: color-file-css (#7e57c2)",
  // Dracula's Selection state — the brightest surface in the palette, and
  // therefore the worst one for a dark-ish identity hue. Listed rather than
  // assumed: `#424450` is legal for `card-selected`, so nothing but this row
  // stops a descriptor landing on it. (The raised card `#343746` now clears
  // 3:1 for every descriptor — the one-step-down shift is what fixed the seven
  // that `#424450` failed before — so it no longer appears here.)
  ".theme-dracula-dark selection: color-file-ts (#0288d1)",
  ".theme-dracula-dark selection: color-file-py (#0288d1)",
  ".theme-dracula-dark selection: color-file-html (#e65100)",
  ".theme-dracula-dark selection: color-file-sass (#ec407a)",
  ".theme-dracula-dark selection: color-file-graphql (#ec407a)",
  ".theme-dracula-dark selection: color-file-java (#f44336)",
  ".theme-dracula-dark selection: color-file-php (#1e88e5)",
];

describe("the file-type descriptor palette", () => {
  // Everything the parse saw, minus the role chips that are excluded BY NAME
  // above. A `file-*` token that is neither a descriptor nor a chip is a
  // classification failure, not something to quietly drop.
  const allNames = [...new Set([...Object.keys(BASE), ...PALETTES.flatMap((p) => Object.keys(p.overrides))])];
  const names = allNames.filter((n) => !ROLE_CHIPS.includes(n));

  it("is a real palette (the descriptors exist as tokens)", () => {
    expect(names.length).toBeGreaterThanOrEqual(20);
  });

  it("covers every dark reading the registry offers (the table cannot shrink)", () => {
    // Non-vacuity of the DERIVATION, not of a measurement. `DARK_SURFACES` is now
    // built from the registry, so the failure this guards is the derivation
    // finding fewer Palettes than the app ships: a `dark` mode registered with no
    // spec row owning it, or a row whose id the registry lost, would drop a
    // Palette out of every contrast gate below and leave the suite green.
    //
    // Pinned against `themeClassNames()` and NOT against a hand-written list, so
    // the cross-check cannot itself go stale when Wave 3 lands four more Palettes
    // — and restricted to `-dark` readings, because a light reading is graded by
    // `LIGHT_ROWS`, never by this table.
    expect(
      DARK_SURFACES.map((row) => row.name).sort(),
      "the dark-surface table does not cover exactly the dark readings the registry offers",
    ).toEqual(
      themeClassNames()
        .filter((className) => className.endsWith("-dark"))
        .map(selectorFor)
        .sort(),
    );
    // And the baseline is really applied: a table that derived the right PALETTES
    // but lost their SURFACES would still pass the check above. Four baseline
    // surfaces per dark reading, plus whatever a palette names beyond it.
    for (const row of DARK_SURFACES) {
      expect(
        row.surfaces.map((surface) => surface.token),
        `${row.name} is missing a baseline descriptor surface`,
      ).toEqual([
        "color-background",
        "color-chat",
        "color-panel",
        "color-card",
        ...(EXTRA_SURFACES[row.name] ?? []).map((surface) => surface.token),
      ]);
      expect(row.surfaces.some((surface) => surface.kind === "rendered"), `${row.name} has no rendered surface`).toBe(true);
    }
  });

  it("classifies every --color-file-* token it found", () => {
    // Dangling-parse net. The old hex-only regex ignored whatever it did not
    // recognise, so a new or renamed token could be tested by accident or
    // skipped by accident with no signal either way. Now every token the parse
    // finds is either a DESCRIPTOR under test or a ROLE CHIP named above, and
    // each block's declaration count is pinned so a parser that quietly found
    // fewer tokens than the file declares cannot pass.
    expect(ROLE_CHIPS.every((n) => allNames.includes(n))).toBe(true);
    const counts = {
      "@theme": Object.keys(BASE).length,
      ...Object.fromEntries(PALETTES.map((p) => [p.name, Object.keys(p.overrides).length])),
    };
    // 25 descriptors + the 3 role chips in the blocks that restate them; Dracula
    // and the four Wave-3 Palettes declare the 25 descriptors only, since
    // `file-node*` are INHERITED from `.dark` by design (see `INHERITED` in
    // `paletteCompleteness.test.ts`). The count is pinned PER BLOCK rather than
    // derived, because that is the whole point: the `counts` object above is built
    // from the parsed CSS, so a pin computed from it would be an identity. A block
    // that quietly lost a descriptor — or a parser that quietly stopped seeing one
    // — has to miss the number.
    expect(counts).toEqual({
      "@theme": 28,
      ".theme-default-dark": 28,
      ".theme-dracula-dark": 25,
      ".theme-everforest-dark": 25,
      ".theme-catppuccin-dark": 25,
      ".theme-ayu-dark": 25,
      ".theme-rose-pine-dark": 25,
      ".theme-kanagawa-dark": 25,
      ".theme-material-expressive-dark": 25,
    });
  });

  it("resolves EVERY descriptor to an opaque colour on every graded surface", () => {
    // The loud half of the parser: a value this file cannot reduce to a hex
    // throws here, by name, instead of vanishing from the map and being graded
    // against the `@theme` base on a surface it never touches.
    for (const p of [
      ...LIGHT_ROWS.map((p) => ({
        name: p.name,
        merged: p.merged,
        surfaces: p.surfaces,
      })),
      ...PALETTES.map((p) => ({
        name: p.name,
        merged: { ...BASE, ...p.overrides },
        surfaces: p.surfaces,
      })),
    ]) {
      for (const name of names) {
        for (const surface of p.surfaces) {
          const raw = p.merged[name];
          expect(raw, `--color-${name} is undeclared in ${p.name}`).toBeTruthy();
          resolveToHex(name, raw!, p.merged, surface.hex);
        }
      }
    }
  });

  for (const p of PALETTES) {
    const onSurface = { ...BASE, ...p.overrides };
    for (const surface of p.surfaces.filter((s) => s.kind === "rendered")) {
      it.each(names)(
        `%s clears 3:1 on the ${p.name} ${surface.label}`,
        (name) => {
          const hex = resolveToHex(name, onSurface[name]!, onSurface, surface.hex);
          expect(
            contrast(hex, surface.hex),
            `${name} (${hex} from "${onSurface[name]}") on ${p.name} ${surface.label} ${surface.hex}`,
          ).toBeGreaterThanOrEqual(3);
        },
      );
    }
  }

  it.each(names)("%s clears 3:1 on the classless base's light page", (name) => {
    // ONE assertion for the classless block, on a surface READ OUT OF THE
    // STYLESHEET rather than remembered. It used to be twenty-five assertions
    // against a hardcoded `#f8f8f8` that EVERY Palette then ran too; that stand-in
    // is gone from every Palette row, and what is left here is the single claim
    // about the classless block, pointing at the reading that renders it.
    //
    // WHY THIS IS NOT A DERIVATION. `@theme` states its page as
    // `var(--color-neutral-50)` and the ramp lives in Tailwind's preflight, in no
    // sheet this file reads, so the resolver refuses it (correctly — guessing is how
    // a hue gets graded on a surface it never paints). `THEME_PAGE_HEX` therefore
    // names `.theme-default-light`'s page and resolves THAT by token; the assertion
    // below grades the alias chain, so a change to either end fails loudly instead of
    // silently re-basing this gate.
    expect(contrast(resolveToHex(name, BASE[name]!, BASE, THEME_PAGE_HEX), THEME_PAGE_HEX)).toBeGreaterThanOrEqual(3);
  });

  it("grades the classless base on the page the stylesheet names, and refuses to guess the alias", () => {
    // The two halves of the claim above, both graded rather than assumed.
    // (a) `@theme`'s page IS a `var()` hop into the neutral ramp, and NO sheet this
    //     file reads restates that ramp token — which is why the resolver refuses it
    //     and why the light half could never derive a page for the classless block.
    //     If either fact changes, `THEME_PAGE_HEX`'s choice of ground has to change
    //     with it, and this is what says so.
    const raw = THEME_ALL["color-background"];
    expect(raw, "@theme must state --color-background").toBeTruthy();
    expect(
      raw,
      "@theme's page stopped aliasing the neutral ramp — the classless base's ground and its prose changed with it",
    ).toMatch(/^var\(--color-neutral-50\)$/);
    for (const path of [DEFAULT_SPEC.baseCssFile, ...SPECS.map((spec) => spec.cssFile)]) {
      expect(
        new RegExp(`--color-neutral-50\\s*:`).test(readCssFile(path)),
        `${path} declares --color-neutral-50, so the resolver CAN read @theme's page and the classless base's ground must become a derivation`,
      ).toBe(false);
    }
    expect(
      isResolvable("color-background", raw!, THEME_ALL, THEME_PAGE_HEX),
      "the resolver started reading @theme's page — the classless base's ground and its prose changed with it",
    ).toBe(false);
    // (b) The ground this gate actually grades on is `.theme-default-light`'s page,
    //     read out of that block and resolved by token — so a Palette that moves its
    //     page moves this ground, and the pin below fails instead of the gate
    //     drifting. The pin is the hex; `THEME_PAGE_HEX` is the derivation, and
    //     equality between them is the whole check.
    expect(THEME_PAGE_HEX).toBe("#f8f8f8");
  });

  it("covers every light reading the registry offers (the light table cannot shrink)", () => {
    // The non-vacuity guard for the LIGHT derivation, mirroring the dark one: a
    // `light` mode registered with no spec row owning it would drop a Palette out of
    // every light assertion below and leave the suite green. Pinned against
    // `themeClassNames()` rather than a hand-written list so a new Palette adds a
    // row here for free.
    expect(
      LIGHT_ROWS.map((row) => row.name).sort(),
      "the light-surface table does not cover exactly the light readings the registry offers",
    ).toEqual(
      themeClassNames()
        .filter((className) => className.endsWith("-light"))
        .map(selectorFor)
        .sort(),
    );
    for (const row of LIGHT_ROWS) {
      expect(
        row.surfaces.map((surface) => surface.token),
        `${row.name} is missing a graded light plane`,
      ).toEqual(LIGHT_BASELINE_SURFACES.map((surface) => surface.token));
    }
  });

  for (const p of LIGHT_ROWS) {
    for (const surface of p.surfaces) {
      it.each(names)(
        `%s clears 3:1 on the ${p.name} ${surface.label}`,
        (name) => {
          const hex = resolveToHex(name, p.merged[name]!, p.merged, surface.hex);
          expect(
            contrast(hex, surface.hex),
            `${name} (${hex} from "${p.merged[name]}") on ${p.name} ${surface.label} ${surface.hex}`,
          ).toBeGreaterThanOrEqual(3);
        },
      );
    }
  }

  it("resolves every surface token to a real reading (the table cannot drift)", () => {
    // The surfaces are named by TOKEN so the palette owns them. That is only
    // safer than hardcoding hexes if the resolution itself is graded — a
    // resolver that quietly fell back to the `@theme` base would grade every
    // descriptor against the wrong surface and still go green, which is the
    // exact failure this file was rewritten to stop. So the RESOLVED readings
    // are pinned here: this is a check on the machinery, not a second source of
    // truth for the palette, and it is expected to need updating whenever a
    // surface deliberately moves.
    const readings = PALETTES.flatMap((p) =>
      p.surfaces.map((s) => `${p.name} ${s.label} = ${s.hex}`),
    );
    expect(readings).toEqual(DARK_SURFACE_READINGS);
  });

  it("resolves every LIGHT surface token to a real reading (the light table cannot drift)", () => {
    // The same machinery check on the light half, for the same reason and pinned
    // the same way: the planes are named by TOKEN, and the resolved readings are
    // what prove the token resolution really ran. A resolver that quietly fell back
    // to `@theme`'s base would grade every light hue against a surface no light
    // reading paints and still go green — which is exactly the failure the one
    // hardcoded light stand-in stood in for. These readings are expected to move
    // when a Palette deliberately moves a plane (Latte and Lotus's two glyph planes
    // did).
    const readings = LIGHT_ROWS.flatMap((p) =>
      p.surfaces.map((s) => `${p.name} ${s.label} = ${s.hex}`),
    );
    expect(readings).toEqual(LIGHT_SURFACE_READINGS);
  });

  it("holds the forbidden surfaces to their pinned failure set (no new hue may be dropped there)", () => {
    // A `forbidden` surface is not "a surface we did not look at" — every
    // descriptor is measured on it, and the set that fails 3:1 is compared to
    // `FORBIDDEN_SURFACE_FAILURES` exactly. So the list cannot rot (an entry
    // whose failure has been fixed fails here) and cannot be widened by
    // accident (a hue that drifts below 3:1 on one of these surfaces fails by
    // name, which is the situation the code-block header was in).
    const found: string[] = [];
    const detail: Record<string, number> = {};
    for (const p of PALETTES) {
      const onSurface = { ...BASE, ...p.overrides };
      for (const surface of p.surfaces.filter((s) => s.kind === "forbidden")) {
        for (const name of names) {
          const hex = resolveToHex(name, onSurface[name]!, onSurface, surface.hex);
          const ratio = contrast(hex, surface.hex);
          if (ratio < 3) {
            const key = `${p.name} ${surface.label}: color-${name} (${hex})`;
            found.push(key);
            detail[key] = Math.round(ratio * 100) / 100;
          }
        }
      }
    }
    expect(
      found.sort(),
      `sub-3:1 descriptors on forbidden surfaces (ratios: ${JSON.stringify(detail)})`,
    ).toEqual([...FORBIDDEN_SURFACE_FAILURES].sort());
    // Non-vacuity: the forbidden set really is being measured, and it really is
    // the WORST surface of each palette (otherwise "forbidden" is a label).
    expect(FORBIDDEN_SURFACE_FAILURES.length).toBeGreaterThan(0);
    for (const p of PALETTES) {
      const rendered = p.surfaces.filter((s) => s.kind === "rendered");
      for (const forbidden of p.surfaces.filter((s) => s.kind === "forbidden")) {
        for (const r of rendered) {
          expect(
            lumOf(forbidden.hex),
            `${p.name} ${forbidden.label} ${forbidden.hex} is not brighter than ${r.label} ${r.hex} — a brighter surface is not a legibility problem for a dark hue`,
          ).toBeGreaterThanOrEqual(lumOf(r.hex));
        }
      }
    }
  });

  it("every descriptor is overridden somewhere in the dark reading", () => {
    // ONE assertion on the MERGED map, not one per block. Checked per block it
    // would be a lie: `.theme-default-dark`'s `file-css` is `#7e57c2`, which
    // EQUALS
    // the `@theme` base and so legitimately "repeats" it there — the hue is
    // already legible on `#161616` (3.47), so restating it would be noise. It
    // only stops repeating once the merge picks up Dracula's `#bd93f9`, the
    // reading `#282a36` needs. What matters is that no descriptor is left
    // WITHOUT a dark reading anywhere in the stylesheet.
    const merged = Object.assign({}, BASE, ...PALETTES.map((p) => p.overrides));
    const missing = names.filter((n) => merged[n] === undefined || merged[n] === BASE[n]);
    // The two hues legible on EVERY surface (light page, both dark pages) at their
    // base value legitimately repeat it: `file-html`'s deep orange and `file-php`'s
    // blue clear 3:1 on `.theme-default-light`'s page, on `#161616` and on
    // `#282a36` alike.
    expect(missing.sort()).toEqual(["file-html", "file-php"]);
  });
});
