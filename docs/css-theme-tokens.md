# Theme token rationale — the `@theme` base readings

Design record for the base token readings in the `@theme` block
(`src/styles/theme.css`). The block itself keeps a one-line pointer to each
section below; the full rationale — including the measured contrast figures —
lives here, because the block is a ~270-declaration list that
`paletteCompleteness.test.ts` parses from disk and the prose used to drown it.

The other blocks keep their records inline: the `.dark` block's comments
explain the dark readings (and the `--color-context-track` split), and the
`.theme-dracula-dark` block (`src/styles/dracula.css`) carries the ADR 0027
spec-gate record, which is its own document and stays with the block.

`src/lib/themeTokens.test.ts` is the gate for the ramp section below (hue
pairing, cool→hot ordering, status-collision, contrast floors) and for the
**row token family** (`--color-row-icon` / `--color-row-verb`), whose rationale
is ADR 0062 rather than a section here — that family's readings are an alias in
every Palette reading except Dracula's (12 of the 13 the registry offers), so
there is no base reading of its own to record.
`src/lib/fileIconContrast.test.ts` grades the descriptor hues against their
real surfaces.

## Font stack (`--font-sans` / `--font-mono`)

  /* Pin the sans stack explicitly so it does NOT drift with Tailwind's
   * version-dependent default. Tailwind 4.3 (this app) changed the default
   * to a longer stack (-apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto,
   * 'Helvetica Neue', 'Noto Sans', Arial, sans-serif, ...); ZCode is on
   * 4.2.2 (ui-sans-serif, system-ui, sans-serif, ...). Left unpinned, a box
   * with Roboto/Segoe installed would render the two apps in different body
   * fonts. Pinning to ZCode's 4.2.2 stack keeps them in lockstep everywhere
   * (on this machine both already resolve to Noto Sans, so no visible
   * change). The app default (Settings' `null` family) resolves to
   * "Noto Sans" FIRST (the `index.html` Google Fonts family) — the system
   * tail below is the offline fallback. */


## File-type descriptors (`--color-file-*`)

  /* FILE-TYPE DESCRIPTOR COLORS (ZCode's DESIGN.md: "Keep file-type icons on
   * their own descriptor colors"). Deliberately NOT the semantic tokens:
   * `--color-brand` is WHITE in default dark (so a `.tsx` chip painted with it
   * rendered colorless), and painting `.rs`/`.py` with `--color-destructive`/
   * `--color-success` claims a file failed or was added.
   *
   * These BASE values are the light-theme-safe shades (every one clears 3:1
   * on the white background — several of ZCode's material-icon fills are pale
   * yellows that vanish there); `.theme-default-dark` overrides them with
   * ZCode's exact glyph fills, which are tuned for a dark surface. A file
   * type is not a light/dark concern, so the pair is the hue's two readings
   * of the same identity — like the git-status hues.
   *
   * The extension → hue mapping follows ZCode's `resolveIconName`. */


## Ramp tokens (`--color-caution`, `--color-thinking-*`)

  /* RAMP TOKENS — the thinking-LEVEL indicator and the context-usage bar.
   * Both were raw Tailwind hues in components (`text-blue-500`,
   * `bg-yellow-500`), which no Palette can move: they would sit unchanged
   * beside Dracula's own orange/purple/yellow and clash.
   *
   * The thinking levels are IDENTITY colors (CONTEXT.md), not statuses: the
   * hue answers "which level is this" — like `--color-file-*` answers "which
   * file type" — so they get their OWN family rather than riding
   * `--color-warning`/`--color-destructive`, which would make a max-effort
   * model read as a failure and would let a Palette re-hue the level. The
   * family pairs with `THINKING_GLYPHS` (src/lib/toolOutput.ts): the glyph is
   * the level's magnitude, the hue its identity. `--color-caution` IS a
   * status — context pressure genuinely is a warning ramp — and slots between
   * `success` and `warning`.
   *
   * These BASE values are the LIGHT reading, and that placement is load-
   * bearing: `applyThemeToDocument` gives default light `.theme-default-light` with NO
   * `.dark` class, and a classless document reads `@theme`, so `@theme` is
   * what a light mode resolves — and the hues these replace did not clear it
   * there. Measured on what ACTUALLY rendered (this repo is Tailwind v4, whose
   * palette is `oklch()`, so `text-blue-500` was `oklch(62.3% 0.214 259.815)` =
   * `#2b7fff` at 3.76:1 on white and `bg-yellow-500` was `#f0b100` at a
   * near-invisible 1.91:1 — not the v3 hexes' 3.68/1.92 that an earlier version
   * of this comment quoted, though the conclusion is identical). The glyph is a
   * level's only signal, so a pale hue is not a contrast
   * warning, it is the signal gone. Each value below is the darkest shade of
   * its own hue that still reads as that hue: the thinking ramp is non-text UI
   * (3:1), `caution` also paints the percentage LABEL so it holds the 4.5:1
   * text floor. The dark readings live in `.dark`, which default dark also gets, so
   * `.theme-default-dark` needs no entry — the same two-reading structure as
   * `--color-file-*`, and the reason `.theme-default-light` must stay silent here:
   * a second light value there would shadow this one and leave a classless
   * document unlegible. */


## A mark's ink is a claim (the state's meaning, not the token's)

This section is PROSE, not a moved `@theme` comment — unlike the three sections
above it, it has no block in `src/styles/theme.css` pointing here. It is the rule
the two passages above already argue for, stated once: `## File-type descriptors`
refuses `--color-destructive`/`--color-success` on `.rs`/`.py` because that
"claims a file failed or was added", and `## Ramp tokens` refuses
`--color-warning`/`--color-destructive` for thinking levels because that "would
make a max-effort model read as a failure". Both are the same rule as this one.

**A status mark takes its ink and its SHAPE from the STATE's meaning. A token's
conventional meaning is a claim, and borrowing it for a state that does not make
that claim is a false statement — not a style choice.**

Two tests, applied per mark:

1. **Does the shape contradict what the app trains that shape to mean?** The app
   spends real ink teaching that a green tick means DONE
   (`SubagentStatusIcon`'s `completed` draws `CheckCircle2` in `text-success`;
   `ChecklistPanel`'s done indicator is a check circle in `text-success`). A
   `ready` card means the opposite — a person is needed NOW — so it wears a bell
   (`docs/features/session-ready-marker.md` § "The mark on the card").
2. **Does the ink assert something the state does not assert?**
   `--color-destructive` is the strongest alarm hue, and every other consumer of
   it states a real failure, a destructive action, or a removal count
   (`DiffCount`'s `-N`). Painting an *offer* with it
   (`updateStore.getUpdatePending()` — "Whether an offer is on the table") claims
   a fault that does not exist.

**No gate can see a violation of this rule, and that is the finding.** Every
colour instrument in the repo grades CONTRAST:
`src/lib/paletteTestKit.ts`'s `GRADED_TEXT_TOKENS` is text-only at a 4.5 floor;
`src/lib/fileIconContrast.test.ts` grades 3:1 but only `--color-file-*`, and names
`color-card` as a *forbidden* surface; the one place a status FILL is graded at 3:1
is `src/lib/paletteCompleteness.test.ts`'s context-bar band table, Dracula only,
against `--color-context-track`. No test reads a component's colour class for
meaning. The only semantic-shaped asserts are **per-site token pins that freeze a
choice after it was made** (`TaskCardReady.test.tsx`, `ChecklistPanel.test.tsx`,
`CodemodeCard.test.tsx`, `tasks/TaskDetailProperties.test.tsx`). The green tick
therefore passed CI **by construction**, not by luck. The instrument that catches
this class is a person looking at the running app.

**Scope limit on "share one hue across the family".** `src/components/TaskCard.tsx:430-431`
justifies the bell's amber with "Since only one mark ever renders, sharing the hue
across the family is coherent rather than ambiguous". That argument is sound ON THE
CARD, because `cardMarkOf` guarantees exactly one glyph. It is NOT a global licence:
app-wide, amber also sits on `ChecklistPanel`'s `in_progress` `◉` (that component's
line 137 — the SidePane TODOS list, not `TasksBoard`, which carries no amber
`in_progress` glyph): a pure progress mark that needs no person. It is the LAST
co-wearer this rule has not dealt with — `SubagentStatusIcon`'s running spinner used
to sit here too, and this rule is what removed it (card #59: a RUNNING mark is
neutral, `text-foreground`). Read that `◉` as an OPEN question, not an endorsement:
nothing here decides its amber is fine, and no owner has ruled on it. Read the
card's sentence as scoped to the card.

**Bullet retired (card #59 shipped).** The sibling bullet that used to sit here —
*A RUNNING mark is neutral, not amber*, filed as **Decided, not yet built** with the
instruction to delete it when #59 closed — is deleted, because its closing condition is
met: `SubagentStatusIcon`'s running spinner and its `STATUS_CHIP_STYLES.running` word
now read `text-foreground`, so the running mark and `SessionStatusMark`'s agree. The
deleted bullet named no record of its own reasoning, so the two are named here instead:
`docs/research/running-mark-neutral-ink.md` (added by the same PR that ships the ink) and
the amendment in
`docs/research/ready-mark-siblings-attention-ink-on-states-that-are-not-attention.md`.

**Decided, and SHIPPED** (the sibling of the bullet above, recorded because the
distinction it draws is the durable half of the decision and lives nowhere else): the
three `text-warning` notes (`TasksBoard` `boost-note`, `TaskDetailDialog` `launch-note`,
`tasks/TaskDetailProperties` `move-note`) were SUCCESS states wearing attention ink and
now carry `text-foreground`. All three still carry `role="status"`; the first two carry
the comments arguing they are not alerts (`move-note` has no comment there — its
`role="status"` is pinned by a test instead), and each of the three now has an ink pin
(`TasksBoardNoteInk.test.tsx`, `TaskDetailDialog.test.tsx`,
`tasks/TaskDetailProperties.test.tsx`) because no colour gate in this repo reads a class
for meaning. **The boost's `Err` arm kept its alarm ink.** `boostNote`
(`Boost::NothingToCompact`: the card moved and a `compact` column had nothing to
compact) is a success with a caveat, so it is neutral; `boostError` (`Boost::Failed`:
the compaction could not even be requested) is a failure, so it renders as an
`IpcErrorLine` with `text-destructive` and `role="alert"`. Neutralising the notes was
therefore a correction of which states are attention states, NOT a decision that amber
is wrong for failures — the two arms are mutually exclusive in Rust, and the board gates
its two `IpcErrorLine`s so a surface never carries two `role="alert"` nodes.

