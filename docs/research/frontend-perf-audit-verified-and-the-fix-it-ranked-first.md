---
status: current
last-verified: 2026-12-07
verified-by: >-
  mixed instruments, all run read-only on 2026-12-07. The audit under review was an external
  report over `src/` and a built `dist/`; every one of its load-bearing claims was re-measured here rather
  than checked for plausibility, and three of them are REFUTED below. **The source re-verification ran at
  `2b352bea` on `main`, not at `efd5151d`**: the first pass was done at `efd5151d` (a task-guard branch) and
  every anchor was then re-checked after rebasing onto `main`, which had moved — PR (#256) (`6bfc6595`,
  "compact Working tool groups … Scratchpad … braille plasma") touched `MessageList.tsx`,
  `TranscriptUnitList.tsx`, `toolGroups.ts`, `unitKeys.ts` and `ToolCallCardHeader.tsx`. Every `file:line`
  anchor in this report was re-read at `2b352bea`; the three that moved are named in §0. **Bundle figures are
  byte counts from the existing `dist/` (built 19:18 on 2026-12-07, i.e. from the `efd5151d` source), never
  milliseconds** — the two `src/` trees differ only in components, not dependencies (#256 added no new
  eager import of `motion` / `three` / `@xyflow` / `@dagrejs` / `tldts`), so the bundle facts hold for both,
  but they were NOT rebuilt. A full `vite build` is OOM-killed on this machine (signal 9, three attempts,
  ~1.7 GB available at the time), so no A/B build was possible and the `motion` byte contribution is
  explicitly UNMEASURED. **Render figures are COUNTS from jsdom, never timings**: `npx vitest run <file>`
  was driven through throwaway probes importing the REAL `applySessionUpdate`, the REAL
  `groupConsecutiveFileWrites` and the REAL `TranscriptUnitRow`, with `MessageBubble`/`ChangesGroupCard`
  replaced by counting wrappers so a row body was countable. Those probes ran against the `efd5151d` source;
  they were NOT re-run at `2b352bea`, and §10 names what (#256)'s `tool-group` unit kind means for them. All
  probes deleted; `git status --porcelain` is empty. **`perf` is not installed here** (`command -v perf` →
  nothing) and the AppImage mounts read-only, so nothing is profiled and no CPU A/B is claimed — see
  `transcript-render-perf-known-gaps.md` §4 for why a CPU measurement on this app is unusable (the peg is
  episodic, ~every 2 minutes, so a 20 s window measures which side of the cycle you landed on).
  **One measurement was attempted and is IMPOSSIBLE from jsdom**: the tail-pinned virtualized window. See
  §5.
task: tsk_f1d85379-afc7-4f2c-93a2-0a3117a893da
---

# Frontend performance — what an audit got right, and the fix it should not have ranked first

An external performance audit of `src/` and `dist/assets/` was checked claim by claim. Its
**numbers** are almost all correct and its **bundle** findings survive; its **render model** does not, and
the part that does not is the part its priority order rests on. This report records the measured position
so the next reader does not re-derive it, and corrects `transcript-render-perf-known-gaps.md` §2, which
describes a `MessageList` that PR #255 replaced.

Three findings carry the report:

1. **The audit's #1 render fix is aimed at the wrong layer.** Stabilising the edit/resend callbacks — and,
   by the same argument, making `units` content-keyed — does not restore row memo in the shipped app. The
   expensive work is one markdown parse per frame on the ONE trailing bubble, and it is already at that
   floor.
2. **`MessageBubble`'s and `useChatSessionDerivations`'s own doc comments are now false**, and PR #255 is
   what made them false. Both are load-bearing prose that a future reader will trust.
3. **The bundle claims conflate shipped weight with startup cost.** The 2.1 MB entry is 100 % of boot parse
   and 16.7 % of shipped bytes; the ~10 MB of Shiki grammars is 0 % of boot parse and real installer weight.

---

### A note on the two hashes this report names

`2b352bea` is **`main`-reachable** and survives every squash-merge; it is the report's authoritative anchor and
the one to re-read.

`efd5151d` is **NOT** — it is the tip of the unmerged task-guard branch `feature/move-task-guard-scope`, and
per the repo's own rule a branch-local hash is never a citation: it dies with that branch's squash-merge. It
appears below only as the label for *the tree the first pass measured and the probes ran against*, and it must
be read alongside the content that identifies the same tree independently:

- the `dist/` build those bundle figures came from (**19:18 on 2026-12-07**, 310 `.js` chunks, entry
  `index-DiAa4nmL.js` at 2,116,869 B), and
- the source state those jsdom counts came from, which §10.5 states plainly was **not** re-run at `main`.

So when `efd5151d` becomes unresolvable, **nothing here becomes unverifiable** — but §5.3's counts stop being
attributable to a commit and remain attributable to a described tree plus a deleted probe. §10 is the part
that survives intact, because it is anchored on `main`.

---

## 1. The audit's verdicts, one per claim

| # | Claim | Verdict | The measurement |
|---|---|---|---|
| 1 | 13 MB / 310 JS files, 2.1 MB entry | **VERIFIED** | `du -sb dist` → 12,846,390; 310 `.js`; entry 2,116,869 B (667,108 gzipped) |
| 2 | **0 `React.lazy` in `src/`** | **VERIFIED** | `grep -rn "lazy(\|Suspense" src/` → empty |
| 3 | xyflow, dagre, tldts, `motion` in the EAGER entry | **VERIFIED** (all four) | see §3 table; `three` is the exception and is correctly lazy |
| 4 | `motion` in exactly 3 files | **VERIFIED** | `QueueRow.tsx`, `QueueRows.tsx`, `QueuedSummaryContent.tsx`, all static imports |
| 5 | Full `"shiki"` entry pulls all grammars | **VERIFIED** | `shiki` → `bundle-full`; 309 grammar chunks emitted |
| 6 | **"~10 MB of dead grammars … parsed and executed on launch"** | **REFUTED** | all 309 are `import()` targets — 0 boot cost. See §2 for the grep trap |
| 7 | **"plus a 608 KB WASM binary … drops the WASM memory overhead"** | **REFUTED** | **no `.wasm` file ships at all**; see §4 |
| 8 | Keystrokes re-render `MessageList` | **VERIFIED** on the consequence, **REFUTED** on the named cause | see §5.1 |
| 9 | Handlers depending on `messages` defeat row memo | **VERIFIED and understated** | see §5.2 — they churn on *every* render, not just streaming frames |
| 10 | `groupConsecutiveFileWrites` mints a fresh wrapper per message | **VERIFIED** | `toolGroups.ts:46,48,51` at `2b352bea` |
| 11 | …and that is what defeats row memo | **REFUTED as stated** | `unit` is 1 of **9** props on the memo'd row; see §5.3 |
| 12 | Markdown re-parses "every visible message" per frame | **REFUTED** | one parse per frame, on the trailing bubble only; see §5.4 |
| 13 | Shiki re-highlights per frame while a fence streams | **VERIFIED** | `AgentMarkdown.tsx:281-304`; `cancelled` guards a stale *write*, not the *compute* |
| 14 | `CodemodeCard`'s duplicate highlighter is a free dedupe | **REFUTED** | a test asserts exactly **2** instances; see §6 |
| 15 | *"lazy-loading the Three.js empty-state film"* is already done | **MISDESCRIBED** | `EmptyStateFilm` is a **static** import; the dynamic boundary is *inside* it |

---

## 2. Startup cost is the entry chunk alone

The audit's bundle section is the strongest part of it, with one conflation that changes the conclusion.

```
du -sb dist                                  → 12846390
du -sb dist/assets                           → 12785059
ls dist/assets/*.js | wc -l                  → 310
stat -c%s dist/assets/index-DiAa4nmL.js      → 2116869
gzip -9 -c <entry> | wc -c                   → 667108   (31.5 %)
```

**The grep trap, recorded because it produces a confident false negative.** Counting dynamic imports with
`grep -o 'import("'` prints **0** and reads exactly like "nothing is lazy". The entry chunk uses **backtick**
template literals:

```python
s.count('import("')   → 0        # the false "nothing is lazy"
s.count('import(`')   → 309      # the truth
```

Set arithmetic then settles static reachability without a manifest: of the 309 targets, `refs - disk` is
empty and `disk - refs` is `{index-DiAa4nmL.js}` — **exactly one statically reachable file, the entry
itself.** So **309 of 310 chunks are lazy and 9.8 MB of the 12.6 MB JS is never parsed at boot.**

That is still a real problem, but it is an *installer-size* problem, and §3 shows it is genuinely shipped.

---

## 3. Shipped weight vs startup cost — the two claims the audit merged

`src-tauri/tauri.conf.json` sets `build.frontendDist: "../dist"` with `bundle.active: true`, and Tauri's own
docs describe `FrontendDist` as the *"assets to embed in the application"*. Verified against a **built**
artifact rather than inferred — `target/release/bundle/appimage/Archimedes.AppDir/usr/bin/archimedes`
(36,406,489 B):

```
grep -c -a 'emacs-lisp-c_oH4hRZ.js'  → 1     # a 771 KB grammar
grep -c -a 'wasm-BnjxR4X6.js'        → 1     # the oniguruma runtime
grep -c -a 'scene-CSDahK7C.js'       → 1     # three.js
grep -c -a 'codeowners-C8r90Shi.js'  → 1     # a 540-byte grammar
```

**Every lazy chunk is embedded in the binary.** "Lazy" here means lazy at *runtime*, not absent from the
installer. Both halves of the audit's claim are therefore half-right, and neither half is the one it stated:

| | bytes | when it costs |
|---|---|---|
| Shipped in the installer | 12,846,390 (whole `dist`) | download + disk, every install |
| Parsed + executed at boot | **2,116,869** | startup, every launch |
| Fetched on first code block | ~1.85 MB (themes + langs) | first fence only |

Library placement in the entry chunk (distinctive identifier counts; minification renames locals but
preserves strings):

| library | in entry? | evidence |
|---|---|---|
| `@xyflow/react` | **yes** | `xyflow`=3, `ReactFlow`=1 |
| `@dagrejs/dagre` | **yes** | `fixupEdgeLabelCoords`=1, `graphlib`=2 |
| `tldts` | **yes** | `publicSuffix`=17, `allowIcannDomains`=5 |
| `motion` | **yes** | `motionValue`=12, `MotionConfig`=5, `LayoutGroup`=3 |
| `three` | **no — correctly lazy** | `WebGLRenderer`/`BufferGeometry` = **0** in entry; 38/15 in `scene-CSDahK7C.js` |

`React.lazy()` on the four eager libraries is therefore a **real startup win** and the audit is right to
recommend it. What is *not* measurable from this machine is its size: the A/B build that would isolate
`motion`'s contribution was OOM-killed three times, so **"drop `motion`, save N bytes" has no N behind it.**
Bounding only: `framer-motion/dist/es` is 1.7 MB across 163 `.mjs` files pre-tree-shake, and the whole entry
gzips to 667 KB.

---

## 4. No WASM ships, and the "WASM memory overhead" claim has no basis

```
find dist -name '*.wasm' | wc -l   → 0
ls dist/assets | sed 's/.*\.//' | sort | uniq -c   → 310 js, 1 css
```

The only base64 WASM in the build is inside `wasm-BnjxR4X6.js` (622,325 B), and it is oniguruma's compiled
regex runtime (`AGFzbQEAAAA` is the base64 of `\0asm`) reached **only** through the bundled `codeToHtml`
path — `engine: () => createOnigurumaEngine(() => import('./wasm-BnjxR4X6.js'))`. The app does not use that
path; it uses `createHighlighter`. Two chunks with similar names are easy to conflate:

| chunk | bytes | role |
|---|---|---|
| `wasm-ByWQv1Qj.js` | 12,000 | the **WebAssembly language grammar** (TextMate patterns) |
| `wasm-BnjxR4X6.js` | 622,325 | the **oniguruma WASM regex runtime** |

In the entry chunk the Shiki bundle-full factory's oniguruma wiring appears **3×** — `Oniguruma`, always
capitalised, and always as an identifier or a `camelCase` name, never lowercase: a re-export
(`createOnigurumaEngine: () => uie`), the JS-engine's warning string, and the lazy `engine:` thunk. The
thunk's body is the proof of laziness:

```js
engine: () => (0, vE.createOnigurumaEngine)(Z(() => import(`./wasm-BnjxR4X6.js`), []))
```

So there is no eager WASM to evict and no boot-time memory overhead to remove. Switching to
`createJavaScriptRegexEngine()` remains defensible for *dist size*, but the stated reason is wrong.

> **Correction applied 2026-12-07 at `2b352bea`.** This paragraph previously read *"`oniguruma` appears 3×
> and `.wasm` **0×** in the entry chunk"*, and the `.wasm` half was **false**: `grep -o '.wasm' <entry> |
> wc -l` → **6**, and `grep -o 'oniguruma'` (lowercase) → **0**, so both figures were inverted by case. Two
> independent reasons the old line was wrong and one trap worth naming:
>
> - **`.wasm` is not 0.** The six hits include the lazy `./wasm-BnjxR4X6.js` and `./wasm-ByWQv1Qj.js` chunk
>   names (each appearing once, inside a backtick `import()`), plus the language id `` `wasm` `` in the
>   grammar table. None is an eager import — see the thunk above.
> - **Lowercase `oniguruma` is 0.** Every occurrence is capitalised (`Oniguruma` × 3, all inside the
>   `camelCase` identifiers `createOnigurumaEngine` / `getDefaultWasmLoader`). A `grep -c oniguruma` that
>   returned 3 was not reading the entry chunk.
> - **The trap is the one §2 already documents.** §2 warns that counting `import("` prints 0 and reads like
>   "nothing is lazy", because the entry uses backticks. The same class of mistake inverts a case-sensitive
>   count. **The conclusion survives; only the evidence was wrong** — and a report whose whole argument is
>   "the audit's numbers are right" cannot carry an inverted one in its own refutation. Recorded here rather
>   than silently fixed, because the next reader who re-runs the old command will get 6 and 0 and conclude
>   this section lied.

The Shiki API claims themselves do hold, checked against v4.4.3 (the installed version) and the official
docs: `shiki/core` exports **`createHighlighterCore`** (not `createHighlighter` — the audit's name is wrong);
explicit `@shikijs/langs/*` imports are the documented form; `createJavaScriptRegexEngine()` exists and is
recommended for browsers. Two caveats the audit omits:

- The JS engine is **strict by default** and throws on an untranslatable pattern. Here a throw is swallowed
  by `CodeBlock`'s bare `catch` → a silent unhighlighted fallback, the exact silent-pass class this repo
  records repeatedly. Any switch needs `forgiving: true` or a gate.
- The docs' own compat table, generated **against 4.4.3**, reports 237/238 languages supported and every id
  in this app's allowlist individually OK.

The app's real allowlist is **10 languages, duplicated byte-identically** in `AgentMarkdown.tsx:95-106` and
`CodemodeCard.tsx:92-103` (both re-read at `2b352bea`; the ten ids are identical); the diff path escapes it deliberately via `loadLanguage()` and covers **35**.

---

## 5. The render path — measured, and the audit's model is wrong

### 5.1 Keystrokes: real consequence, wrong cause

`draft` is `ChatStream` state (`ChatStream.tsx:242`) and `MessageList` is `memo`'d with no custom
comparator (`MessageList.tsx:904`), so every keystroke does re-render the list. But the audit blames
`useChatSessionDerivations` minting fresh arrays, and **that hook cannot see `draft`** — it closes over
`useSessions` and `useInteractive` only. Memoising its three arrays changes no prop identity `ChatStream`
hands down: `prompts`, `childGates`, `loadOlder` and the composer props still churn. A probe confirmed the
mechanism in isolation (11 keystrokes → 12 list renders with a stable callback) but the fix the audit
prescribes is not the lever.

**The doc comment it argues against is half-false now.** `useChatSessionDerivations.ts:25-29` says
`useMemo` would "mint new identities as a *change* with no consumer reading identity". Three consumers that
read identity were added by **PR #255**: the `virtuosoContext` memo (`MessageList.tsx:759`, whose deps
literally include `stackedAskRequests` and `turnDiffs`) and both `unitKeys` memos (`MessageList.tsx:377`,
`TranscriptUnitList.tsx:172`). A **fourth** is already wired at both trees and is worth naming because it
constrains §5.3's fix: `useFirstItemIndex(units, …)` at `MessageList.tsx:378` matches by exact `Message`
reference first. It was NOT added by #256 — `git show efd5151d:src/components/chat/MessageList.tsx` has the
same call — it simply was not counted on the first pass. See §10.4. The comment's *React
semantics* are right; its *premise about consumers* is not.

### 5.2 The handlers churn on every render, not just streaming frames

Both dep arrays contain at least one value that is **fresh every render regardless of `messages`**:

| handler | deps | the unstable extra |
|---|---|---|
| `handleEditUserMessage` (`:632`, deps at `:677`) | `[composerLocked, rewinding, messages, restorePersistedImages]` | `restorePersistedImages` — a bare `function` in `useChatAttachments.ts:539`; `grep -c useCallback` on that file → **0** |
| `handleResendUserMessage` (`:680`, deps at `:735`) | `[composerLocked, rewinding, messages, isLive, canResume, sendText]` | `sendText` — a bare `const` in `useChatPromptDispatch.ts:247`; `grep -c useCallback` → **0** |

So the audit *understates* its own case: these recreate on every keystroke and every quip rotation, not
only on streaming frames. The fix it proposes is also cheaper than it thinks — both handlers **already**
take the session from `activeSessionIdRef.current` (`:634, :655, :682, :697, :704`; the ref is re-synced at
`:273`), so the ref-for-stale-reads pattern exists in the very handlers being fixed, and `messages` is in the deps only as an *argument* to
`rewindTranscriptToUserMessage`, never as an identity read.

### 5.3 `unit` is 1 of 9 props — which is why the "obvious" fix buys nothing

`groupConsecutiveFileWrites` does mint a fresh wrapper per message (`toolGroups.ts:46,48,51` — the three
`units.push({ kind: … })` sites, re-located at `2b352bea`; #256 inserted 23 lines of doc comment above them),
and the call site **is** memoised (`ChatStream.tsx:195`, `useMemo(…, [messages])`), so wrappers churn once per
`messages` change. Measured over 10 real frames on a 30-message transcript:

```
29 / 30 message OBJECTS keep identity      (the reducer splices — transcript/reducer.ts:265-271)
29 / 29 unit WRAPPERS change identity      (fresh object per message)
```

An identity-preserving grouper (reuse `prev[i]` when `prev[i].message === next[i]`) takes that to **1 / 29**,
and with real React + real `TranscriptUnitRow` that is 290 → 10 row renders. **But it does not survive
contact with the shipped prop set.** `TranscriptUnitRow` is `memo`'d on **all nine**
props of `TranscriptUnitRowProps` (`TranscriptUnitList.tsx:62`), and `MessageList`'s `itemContent`
passes all nine as well (`MessageList.tsx:857-873`) — there is no optional prop left out at the call
site, so the count is 9, not 7:

```tsx
unit            ← stabilised by the fix
isLast          ← stable
inTurn          ← stable
sessionId       ← stable
askRequests     ← fresh per ChatStream render   (5.1)
onResendUserMessage ← fresh per render          (5.2)
onEditUserMessage   ← fresh per render          (5.2)
userActionsDisabled ← boolean, stable
className       ← cn() re-evaluated
```

A second measurement holding the *other* props stable showed **30 row bodies per frame both before and
after** the grouper, in both a stubbed and the real-Virtuoso configuration — because `MessageBubble`'s own
memo already caps the expensive work at **1 per frame**:

```
                                   row bodies/frame   react-markdown parses/frame
  current code                               30                    1
  + identity-preserving grouper              30                    1     ← no change
  + grouper, MessageBubble memo REMOVED      30                    8     ← not the shipped config
```

The 29× is real **only** in the last row, which is a configuration the app does not ship and would be a
regression to adopt. **Fixing `unit` alone changes zero rows.** The audit's framing — and §2 of the
known-gaps doc, which recommends the same fix — both aim here.

### 5.4 What actually costs per frame

One `<ReactMarkdown>` invocation builds a whole `unified()` pipeline and re-parses the full string
(`react-markdown/lib/index.js:175-179`, `:262`; no memo cache anywhere in the package), plus one async
`codeToHtml` when the reply contains a fence. Both belong to the **trailing** bubble — the one whose
message object the reducer actually replaced. `grep -rln react-markdown src/` finds exactly one renderer in
the whole transcript, and the only other markdown sites are collapsed-by-default (`SubagentDelegatingCard`,
gated on `responseOpen`) and user rows (`TaskPromptCard`).

The rate is bounded by machinery the audit does not credit: `src/lib/batchSessionUpdates.ts` coalesces
`session-update` events into **one `setState` per `requestAnimationFrame`**, and its header records the
measurement — *"~1000 chunks/sec … ~1000 renders/sec saturates the webview main thread … Batching to one
`setState` per `requestAnimationFrame` caps renders at the display refresh rate (~60/sec)"*. So "every
frame" means **~60/sec**, and the expensive work is ~60 parses/sec plus ~60 Shiki highlights/sec on a
growing string.

`CodeBlock`'s effect (`AgentMarkdown.tsx:281-304`) genuinely re-fires every frame: `codeToHtml` runs inside
`.then` on an already-resolved promise, so it fires on the next microtask before the next paint; `cancelled`
prevents a stale `setHtml`, not the tokenization. Each resolution also sets a **new HTML string**, so
`dangerouslySetInnerHTML` swaps the whole subtree per frame.

---

## 6. The `CodemodeCard` dedupe is not free

`src/lib/paletteCompleteness.test.ts` asserts the fallback theme is loaded by **exactly two** instances
(`:2420-2424`):

```ts
expect(loaded.filter((id) => id === SHIKI_FALLBACK_THEME).length,
  `both highlighter singletons must have loaded the fallback "${SHIKI_FALLBACK_THEME}"`).toBe(2);
```

Reusing `getShikiHighlighter()` in `CodemodeCard` reddens that immediately (`1 !== 2`), and the surrounding
`[...loadedShikiThemes(), ...loadedCodemodeShikiThemes()]` concatenations degenerate into asserting one fact
twice — the silent-pass shape the gate exists to prevent. **It is a real dedupe requiring a gate rewrite,
not a drive-by.**

Two adjacent findings worth keeping:

- `AgentMarkdown.tsx:74-75` claims the completeness test *"reads the list from THIS file's source"*. **It
  does not** — the test calls the real accessors and reads `getLoadedThemes()`, deliberately, so an
  assertion cannot compare an expression with itself. A doc comment lying about its own gate.
- A suspected bug was raised and **dismissed**: `toolDiff.ts:143-145` maps `sh`/`bash`/`zsh` → `"bash"`, and
  `"bash"` is an alias of `shellscript`, not an id. But `DiffBlock.tsx:82` tests `effectiveLang in
  bundledLanguages`, and that object carries **346 keys — ids *and* aliases** (verified: `"bash" in
  bundledLanguages` → `true`). The shell-diff path works. Recorded so nobody re-raises it.

---

## 7. Unresolved contradictions

**The two render measurements disagree, and the resolution is the finding.** One probe measured 290 → 10 row
renders from the grouper fix; another measured 30/frame with no change. Both are correct: the first also
stabilised the surrounding props, the second did not. **The disagreement is evidence for §5.3** — `unit`
identity is not the binding constraint, so a fix that addresses only it is unmeasurable in situ. This is
not a contradiction to resolve away; it is the reason the fix is low-priority.

---

## 8. Gaps

1. **No wall-clock number exists anywhere in this report, and none can be produced here.** Every render
   figure is a jsdom count. Per `transcript-render-perf-known-gaps.md` §4 the app's peg is episodic
   (~every 2 min), so a CPU A/B measures the wrong thing; `perf` is absent and the AppImage mounts
   read-only. **Do not convert a count in this report into a millisecond.**
2. **The tail-pinned virtualized window is not measurable from jsdom — attempted and impossible.** The real
   app pins to the bottom (`initialTopMostItemIndex={{ index: "LAST" }}`, `MessageList.tsx:803`), but
   `src/test/setup.tsx:7-10` deliberately *strips* that prop because it renders **0 rows synchronously**.
   Keeping the prop instead yields 0 DOM rows; the scroller reports `clientHeight=0 scrollHeight=0
   offsetHeight=0`, so Virtuoso's window arithmetic yields nothing. Scrolling could not force it either.
   **This is the single number that would settle §5.3's real-world size**, and it needs a browser (or a
   DevTools profile of a live build), not a probe.
3. **`motion`'s byte contribution to the entry** — needs an A/B build; OOM-killed 3×.
4. **Per-call `codeToHtml` cost** — Node microbenchmarks OOM-killed. §5.4 establishes the *mechanism*, not
   the magnitude.
5. **`SubagentTranscript` calls `groupConsecutiveFileWrites` with no `useMemo`** (`:79` at `2b352bea`; the
   first pass guessed "~line 102" without measuring it), so it churns
   unconditionally. Not measured; it is not the main chat surface.

## 9. Next step

Rank by measured payoff, not by the audit's order:

1. **Fix the two false doc comments** (`MessageBubble.tsx:256-260`, `useChatSessionDerivations.ts:25-29`;
   both re-read at `2b352bea`, both still false — §10.1). Both assert something PR #255 made false, and both
   will be trusted by the next reader. Cheapest item on the list and the only one with zero behavioural risk.
2. **Stabilise the handler/hook churn** (§5.2) — `restorePersistedImages` and `sendText` are the cheapest
   real wins because they churn on *every* render, and the ref pattern already exists in the handlers.
3. **`React.lazy()` the four eager libraries** (§3) — a genuine startup win, but measure the delta rather
   than assuming `motion` is the prize.
4. **The trailing bubble's parse + highlight** (§5.4) — the only real per-frame cost. The block-splitting
   fix has shipped precedent (LibreChat #13576 reports −88 % renders / ~2.3× on an 80-step message, and
   records that per-component `memo` *cannot* fix it), but it is a large change with four repo-specific
   costs: mdast-offset splitting, cross-block reference links, index-based keys, and
   `AgentMarkdown.test.tsx` reading `container.firstElementChild`.
5. **Do not** start with `unit` identity or the `CodemodeCard` dedupe without first closing gap 2 — the
   first is unmeasurable in situ and the second breaks a gate by design. **Since the first pass this got
   harder, not easier** (§10.4): `tool-group` holds `.messages`, not `.message`, so the grouper predicate
   must become kind-aware, and the union-narrowing trap already bit `unitContainsMessage` once.

**What changed the ranking: nothing.** PR #256 landed between the two passes and moved five anchors, deleted
one comment this report's companion doc had called misleading, and added a unit kind that complicates item 5.
It added no new eager library import, touched neither of item 1's two doc comments, and left the prop set that
makes items 2 and 5 worth their cost exactly as it was.

**Next step for a reader who wants to act:** items 1 and 2 need no measurement and no browser — start there.
Gap 2 (the tail-pinned virtualized window) still gates any claim about row shells, and it still needs a
browser, not a probe. §10.5 is the limit on everything in §5.3: the counts are from `efd5151d` and must be
rebuilt against a `tool-group`-producing fixture before anyone treats them as a measurement of `main`.
---

## 10. Re-verified on `main` (`2b352bea`): what PR #256 changed

Every anchor above was re-read at `2b352bea` after the first pass at `efd5151d`. `main` had moved: PR #256
(`6bfc6595`, "compact Working tool groups, ephemeral Scratchpad, and braille plasma empty state") landed
between the two. It touches this report's subject in five ways — four are corrections, one is a genuine new
cost that narrows a recommendation.

### 10.1 Five anchors moved; all conclusions survive

| Anchor | At `efd5151d` | At `2b352bea` | Verdict |
|---|---|---|---|
| `ChatStream.tsx` `units` memo | `:194` | `:195` | moved by one line |
| `ChatStream.tsx` `draft` state | `:241` | `:242` | moved by one line |
| `ChatStream.tsx` the two handlers | `:676` / `:734` | `:632` / `:680` | moved ~45 lines |
| `toolGroups.ts` wrapper-mint sites | `:23,24,32` | `:46,48,51` | moved ~23 lines of doc comment |
| `AgentMarkdown.tsx` CodeBlock effect | `:279-302` | `:281-304` | moved by two lines |

The two doc comments that are the report's recommended item 1 are **both still there and still false** at
`2b352bea`: `MessageBubble.tsx:256-260` still ends *"Only the changed bubble re-renders now."* (`:260`) and
`useChatSessionDerivations.ts:29` still says *"with no consumer reading identity"*. Item 1 is unaffected.

### 10.2 A comment §2 of the known-gaps doc called misleading was DELETED by #256

The known-gaps correction said `toolGroups.ts`'s own doc comment (*"Pure — re-derived per render"*) "is
itself now misleading". **It no longer exists** — #256 deleted it. `git show efd5151d:src/lib/toolGroups.ts`
carries it at `:16`; at `2b352bea`, `grep -c 're-derived' src/lib/toolGroups.ts` → **0**. The correction is
kept in the doc with a strikethrough rather than removed, because the claim was true when written and a
future reader needs to know it is moot, not wrong.

### 10.3 `TranscriptUnitRow` has NINE props, not seven

The report's §5.3 heading and the known-gaps correction both said **seven**, and both enumerated nine in the
very list beside them. `TranscriptUnitRowProps` has nine members and `MessageList`'s `itemContent` passes all
nine, in **both** trees — this was an error in the report, not drift between the trees. Corrected to nine in
both documents. **The direction of the finding is unchanged and slightly strengthened**: the denominator of
"1 of N props" is larger, so the single-prop fix is *further* from binding, not closer.

### 10.4 A fourth identity-reading consumer (mis-attributed on the first pass) — and a new unit kind

Two changes bear on the recommendation in §5.3:

- **`useFirstItemIndex(units, …)` is an identity-reading consumer — and it was already there.** This is a
  correction to this report's own first pass, not a change #256 made: `git show
  efd5151d:src/components/chat/MessageList.tsx` carries the same call at the same line, and
  `useFirstItemIndex.ts`'s "exact `Message` reference first … so prepended messages that share a fallback
  key like `thought:default` can never hijack the anchor" comment predates `main`. #256 changed only ONE line
  in it (`firstMessageOf`'s ternary flipped from `=== "changes-group"` to `=== "single"`, forced by the new
  unit kind). §5.1 now names four identity-reading consumers where it named three; the count was simply
  wrong before, in the direction of understating the constraint on §5.3's fix.
- **`RenderUnit` gained a third kind, `tool-group`** (`toolGroups.ts:10`, `WorkingGroupCard`, added by
  `6bfc6595`), so a run of ≥2 work messages that is not all-`write`/`edit` now folds into a group wrapper
  too. This makes the recommended identity-preserving grouper **harder, not easier**: a grouper keyed on
  `prev[i].message === next[i]` cannot work for a `tool-group` at all, since it holds **no** `.message`
  field — only `.messages`. The predicate must become kind-aware. The same union-narrowing trap already bit
  this codebase once: `unitContainsMessage` had to be widened to `const messages: Message[] = unit.messages`
  because "`Array<T>.includes` on such a union resolves its parameter to the narrowest member — which then
  rejects the other one's elements". **Attribution matters here:** that widening landed in `2b352bea` (the
  follow-up that unbreak main's build), NOT in `6bfc6595` — `git show 6bfc6595 -- src/lib/transcript/unitKeys.ts`
  does not contain it. Anyone implementing the grouper should expect the same class of fix in the same place.

**Nothing here reverses §5.3's conclusion.** Of the nine props, three are the ones that churn —
`askRequests`, `onResendUserMessage`, `onEditUserMessage` — and #256 changed none of them; #256 also added no
new eager import of `motion` / `three` / `@xyflow` / `@dagrejs` / `tldts` (`git diff a42c1954 main -- src/`
shows no such line). So §3's bundle table and §9's ranking both stand.

### 10.5 What was NOT re-run, and why that is a stated limit rather than an oversight

The jsdom render probes (§5.3's 290 → 290, the 30-row-body-per-frame table) were run against the
`efd5151d` source and were **not** re-run at `2b352bea`. They cannot be read as a measurement of `main` as
shipped: #256's `tool-group` kind means a real transcript now folds more runs into wrappers, which changes
the 29/30 message-identity ratio the measurement was built on. The probes imported the real grouper, so a
re-run would need a transcript whose work-message runs actually trigger `tool-group`. §9's ranking does not
depend on the probes — items 1 and 2 are doc-comment and hook-memoisation fixes whose payoff is argued from
prop identity, not from the counts — but **anyone re-measuring on `main` must rebuild the probe against a
`tool-group`-producing fixture rather than reusing the old numbers.**

The bundle figures in §2 and §3 are likewise read from the `dist/` built at `efd5151d` and were not
rebuilt; the dependency set is identical between the two trees, so the byte counts describe both, but they
describe neither tree's *future* build.
