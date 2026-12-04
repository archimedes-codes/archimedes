---
status: accepted
date: 2026-12-04
superseded-by:
task: tsk_c06189d2-5ccc-4c95-96ee-e144db89dcdf
verified-by: >-
  make palette-preview (scripts/palette-preview.mjs, which grades the REAL compiled
  stylesheet in headless Chrome with alpha composited over the real ancestor backdrop),
  run at this branch's fix commit — the commit that retired the two consumer sites and
  re-hued the two role violations — and re-run at this commit for every figure published
  in docs/features/palettes.md; plus npx vitest run src/lib/accentRole.test.ts for the
  role gate, and the per-file re-count
  grep -cE '^\s+expiresAt: 4\.5,$' src/lib/palettes/*.ts for the 97. Every path and
  symbol cited below was grepped to exist at this commit.
---

# The **accent** is not a **text colour** in this app: the role is **retired**, not re-tuned, and the two deciding surfaces are `--color-composer` and `--color-chat`

`--color-accent` had drifted into a role no palette in this set documents — an emphasis hue painted as
**text** on two de-emphasised metadata labels, the subagent **thinking level**. Six light readings put
that label under the text floor on the plane it actually sits on, and Rosé Pine Dawn's put it at
**exactly 1.00**, because the token's value there *is* that reading's own `--color-chat`. The card
asked whether 4.5 was even the right bar. It is not, and the answer was already in the repo's own
ledger.

We decided four things:

1. **The accent is not a text colour in this app.** The role is **retired**, not re-tuned. Both
   consumer sites now use the neutral caption ladder their own siblings already use
   (`text-foreground-subtle`), in `SubagentDelegatingCard`'s `metadataParts` and in
   `SubagentDetailHost`'s sheet-header span. `--color-accent` stays **declared** in all 13 readings —
   retiring the role orphans no token (spec fidelity, the declaration arithmetic, and
   `MEANINGFUL_TOKENS` all depend on the declaration existing).
2. **There are TWO deciding surfaces, and they are named by token:** **`--color-composer`** — the
   subagent **directory row**, which sits inside the `rounded-xl bg-composer` card that
   `SubagentDelegatingCard` wraps its `rows.map` in, on a `ghost` row that is transparent at rest — and
   **`--color-chat`** — the **transcript sheet header**, `SubagentDetailHost`'s `<main … bg-chat>`
   island, whose header row declares no background of its own so the island shows through. **The page
   and the panel are both the wrong plane.** `--color-panel` grades a surface neither consumer uses at
   all; `--color-background` is worse because it is *unstable* — measured across the six light readings
   the page hex coincides with the composer plane in four, with the chat plane in one, and with neither
   in one, so a page-based figure silently grades a different consumer in each reading. That is how the
   number this app's own palette doc published (everforest light "3.13") turned out to be a
   **panel** figure wearing a **page** label. **Both real planes are graded and the worse of the two is
   published.**
3. **Exactly two readings are re-hued**, to a hue each palette *already publishes*: `.theme-rose-pine-light`
   `#f4ede8` → **`#d7827e`** (dawn's `rose`) and `.theme-catppuccin-light` `#dc8a78` → **`#209fb5`**
   (Latte `sapphire`). Both are already in their row's `publishedHexes` (`rose-pine.ts` names
   `"#d7827e", // rose`; `catppuccin.ts` carries `sapphire: "#209fb5"`), so **no spec row was edited**
   and no hex was invented in a transcribed palette.
4. **The role is pinned by a source-text gate, not a ratio gate** — `src/lib/accentRole.test.ts`: the
   accent *text* utility appears at zero consumer sites under `src/` (comments stripped first), and
   `--color-accent` never equals a surface token's literal in its own block.

## Why not the ratio: the app already answered it, 97 times

The card's question — *is 4.5 even the right bar for this label?* — is answered by the palette spec
rows, not by taste. Re-counted at this commit with
`grep -cE '^\s+expiresAt: 4\.5,$' src/lib/palettes/*.ts`, counting **real object properties**:

| file | `expiresAt: 4.5` pins |
|---|---|
| `everforest.ts` | 27 |
| `kanagawa.ts` | 19 |
| `catppuccin.ts` | 15 |
| `ayu.ts` | 12 |
| `rose-pine.ts` | 12 |
| `default.ts` | 9 |
| `dracula.ts` | 3 |
| **total** | **97** |

A naive `grep 'expiresAt: 4.5'` returns **109**, because the phrase also appears in doc-comments — the
exact "count it, do not recall it" lesson ADR 0027 records and `docs/features/palettes.md` repeats.
(The 97 sit alongside one pin at a different bar, Catppuccin Latte's `color-foreground` at `6.5`, for
**98** pins in total.)

The ladder this fix moves the label onto is itself one of the exempted ones. `everforest.ts`'s
**light** block exempts `color-foreground-subtle` at floor **2.55** and `color-foreground-subtlest` at
**2.11**, the light reason naming the property the token exists to buy: *"the reason it cannot be
lifted to 4.5 without becoming the body copy"*. The sharper phrasing — *"the de-emphasis tier IS the
body copy, and separation, not legibility, is what this token exists to buy"* — is in the **dark**
reading of the same file, and the two must not be blended: they are different readings with different
floors (dark's `color-foreground-subtle` sits at 4.29, not 2.55).

**Consequence, stated so nobody over-claims later:** after this change the thinking label still reads
below 4.5 in two readings — **everforest light ≈ 2.77** and **kanagawa light ≈ 3.31**, on the composer
card — because it inherits the de-emphasis walls recorded above. That is *correct* for a de-emphasis
tier. It is not a pass and must not be reported as one. The same label in the seven **dark** readings,
where the role was never broken, reads 4.44 to 9.91 on the same two planes — so the wall is a property
of the de-emphasis tier, not of light mode, and no re-tune of an accent was ever going to move it.

## Why two hexes and not six

The two value changes are **role** corrections, and they stand on their own evidence regardless of the
role decision above:

- **Rosé Pine Dawn** painted `#f4ede8` as text. That hex is Rosé Pine's `highlightLow`, which the
  scheme's own role table documents as *"cursor line"* — a **background** token used as an ink — and in
  this app's block it is *also* `--color-chat`, so the label rendered invisible on the plane it sits on.
- **Catppuccin Latte** painted `rosewater` as text. Catppuccin's style guide documents `rosewater` as
  **Cursor / Macros / color17**, never as text, and its General Usage table says **"On Accent | Base"**
  — accents there are surfaces you write Base on, i.e. **fills**.

The other four light accents are left exactly as they are: each is a text-shaped hue in its own scheme,
and after this change **nothing paints any of them as text**. Re-tuning six palettes to rescue a role
that no longer has a consumer would be six value changes to fix a defect that no longer renders.

## The Rosé Pine / terminal-cyan sharing, by name

Re-huing rose-pine light to `#d7827e` makes `--color-accent` share its hex with that block's
`--color-terminal-cyan` and `--color-terminal-bright-cyan`. **This is accepted, not overlooked**, and
it is recorded here rather than left as a surprise:

- `.theme-rose-pine-dark` already does the identical thing — `--color-accent`, `--color-terminal-cyan`
  and `--color-terminal-bright-cyan` are all `#ebbcba` (rose). The light reading now matches its dark
  sibling's precedent rather than inventing a new collision.
- The ANSI table reuses the scheme's own syntax hues *by construction*, which is precisely why the
  `--color-terminal-*` family is **deliberately excluded** from `MEANINGFUL_TOKENS` — the exclusion is
  documented above that constant in `src/lib/themeTokens.test.ts`, whose comment states the reason:
  *"No terminal token paints UI today, so none can be mistaken for a status."*

## The survey that decided it

The full evidence is **§7 of `docs/research/surface-separation-the-fallback-adr-0096-assumed-does-not-exist.md`**,
which is on this branch and is the record; only the shape of the finding is repeated here.

Every design system that ships accent-as-text holds it at **L\* 40–46** in light mode and uses it for
**interactive or emphatic** labels: M3's `tertiary` is tone 40, Primer's `fgColor-accent` and Fluent's
`colorBrandForeground1` land in the same band, Bootstrap ships a separate `{color}-text-emphasis`. The
six light accents here sit at L\* 58–68, rose-pine at 94, and both consumers are **de-emphasis**
metadata sitting beside `text-foreground-subtle` siblings. The clinching case is Dracula's own official
light variant, **Alucard**: its maintainers re-darkened *every* hue into that band (L\* 35.6–47.1), all
seven clearing 4.5 on a light page — the same family, authored light, doing the thing this card was
asking six other palettes to do. The research doc also reports the counter-evidence fairly: "the accent
is never a text colour" is **false** in the industry; what is true is narrower — where an accent is
text it is dark, interactive, and paired with an on-accent ink, and this token violated all three.

## Alternatives considered and rejected

1. **Six new light hexes.** Rejected: it **invents values in transcribed palettes**, which the
   spec-fidelity gate rejects by name; it buys six new collision chances against the surface, status
   and identity sets; and it leaves an **emphasis hue on a de-emphasis tier**, which is the actual
   category error the survey in §7 identifies.
2. **Add `"color-accent"` to `GRADED_TEXT_TOKENS`** in `src/lib/paletteTestKit.ts`. Rejected: it
   asserts a bar this change's own evidence rejects (97 exemptions above), and it reddens
   `paletteCompleteness.test.ts`, which carries a local copy of that list and is pinned at its exact
   ledgered code-line count — so the "one-line change" needs a size-ledger `--update` and a
   justification it does not deserve.
3. **Lower the floor.** Rejected: nothing measured supports it. The floors here are not inherited from
   a rule nobody checked; each is a published hue's worst resting reading with a reason attached.

## A build fact that outlives this change

**A Tailwind utility name that appears only inside a comment still ships in the bundle.** Proven by
`bg-card-selected`: it appears exactly once under `src/`, inside a comment, and still emits
`.bg-card-selected{…}` in the built sheet. The same is now true of the retired utility — its rule is
still in `dist/`, because several palette comments still quote the name. **Therefore this retirement is
proven by the source-text gate and never by a `dist/` grep**, and the comments that quote the old name
are durable history, not missed consumers. Deleting them to force a utility out of the bundle is the
wrong trade.

## Does not re-decide, and does not do

- **Does not re-decide the ladder.** ADR 0096 (design the ladder against Dracula; a palette that
  collapses a step degrades) and ADR 0105 (light ladders plateau; alpha refused on surfaces) stand
  untouched. This change moves **no surface token**.
- **Does not register Alucard.** Dracula's official light variant remains **deferred, not rejected**,
  on `docs/features/palettes.md`'s own Open list. §7 cites it as *evidence about a hue band*, not as a
  shipping decision.
- **Does not touch the identity-hue gate.** `fileIconContrast.test.ts`'s missing light half (one
  hardcoded `LIGHT_BG`, no palette dimension) is the same silent-pass *class* on a different token
  family, and it stays on its own card.
- **Does not widen `SURFACE_TOKEN_PATTERN`, `RAMP_BLOCKS`, or `MEANINGFUL_TOKENS`**, and does not add a
  general accent-equals-surface distinctness gate beyond the one the role test carries.

## Related

**ADR 0027** — the `Palette` axis itself, and the "count it, do not recall it" lesson this file applies
twice. **ADR 0096** and **ADR 0105** — the surface ladder and the alpha rule, explicitly not
re-decided here. **ADR 0062** (transcript-row hues are palette-owned decoration) and **ADR 0071** (the
empty-state film paints with its own opaque token) are the two precedents for pinning a **role** rather
than a value: each closes a case where a token was read as something its palette never meant it to be.
**ADR 0125** supplies the citation discipline used throughout — file + symbol + test name, then
ADR/issue number, never a branch-local hash. The measured survey, the industry comparison and the
surface-separation question the accent was folded into:
`docs/research/surface-separation-the-fallback-adr-0096-assumed-does-not-exist.md`. The census this
change corrects: `docs/features/palettes.md`.
