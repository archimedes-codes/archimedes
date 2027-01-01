import { describe, expect, it } from "vitest";
import { extractTargetInfo } from "./subagentActivity";
import { normalizeToolOutput } from "./toolOutput";

/**
 * THE `details` WIRE-VOCABULARY REGISTRY (finding 5, TS half).
 *
 * ---------------------------------------------------------------------------
 * WHAT THIS FILE PINS, AND WHY IT IS A REGISTRY AND NOT A PARITY TEST
 * ---------------------------------------------------------------------------
 *
 * The `details` value of a tool result is NOT an event name — it is a **value
 * vocabulary inside one frame** (the `tool_result` frame). `src/lib/ipc/events.ts`
 * (:21–31) states the rule for the OTHER half of the wire — a constant's VALUE is
 * the contract, so `events.test.ts` pins every event-name string byte-for-byte on
 * the TS side — and it explicitly refuses a Rust-parity GREP for event names,
 * because names flow dynamically through the sink and such a grep is incomplete by
 * construction. This file applies the endorsed half of that rule to `details`:
 * each side of the wire pins its OWN vocabulary with its OWN test, and the two
 * halves agree because they reproduce the SAME list, not because one greps the
 * other. The TS-side pin is this file. Its counterpart is task08's Rust producer
 * enumeration + the `tool_result_response_value` round-trip pin.
 *
 * The two vocabularies — what the Rust producers emit and what the TS readers
 * read — are TWO OVERLAPPING SETS, not one. So `assertEquals(readerSet,
 * producerSet)` would be wrong on the facts and this file does not assert it. It
 * asserts per-key OWNERSHIP with two annotated lists, and every disagreement
 * between them is a named, reasoned member of one of them.
 *
 * THE SPLIT RULE (the one sentence every annotation below is written against):
 *
 *   **legacy = a field the TS reader reads that NO current producer emits.**
 *
 * NOT "a name only TypeScript uses". `results`, `exitCode` and `status` are
 * emitted by live Rust producers AND read by TS; `error` is emitted AND read. A
 * naive "TS-only by name" flag would file all four under legacy, and a
 * producer-side deletion would then look safe. It is not. Any edit on either side
 * MOVES a key between the two annotated lists; it never silently adds one.
 *
 * ---------------------------------------------------------------------------
 * THE ONE AGREED PRODUCER LIST — FROZEN, NOT RE-DERIVED
 * ---------------------------------------------------------------------------
 *
 * `PRODUCER_KEYS` (Part 1) is the FROZEN copy of the 54-key producer union that
 * the plan re-derived from the tree ONCE, at plan time, by enumerating every
 * production `details: Some(json!({...}))` / `ToolResult::ok_text(.., Some(json!(..)))`
 * site. Those producers have since moved OUT of this repository — the agent engine
 * now lives in the `fulcrum` crate, not in `src-tauri/` — so this list is
 * deliberately NOT re-derivable from this tree, and THIS constant is the version
 * of record. task08's planner copies it verbatim, so the two halves agree by
 * construction; drift between them is this guard's own first test subject. A NEW
 * key appearing on either side is a live wire change to be reported and moved
 * between the two annotated lists, never a silent edit of this constant.
 *
 * ---------------------------------------------------------------------------
 * VERIFICATION RECORD (the tree-first re-check this file owes its numbers)
 * ---------------------------------------------------------------------------
 *
 * The frozen 34-key list was re-checked against the engine AS IT WAS THEN, after
 * task06's PR #137 rewrite of `interactive/mod.rs`: every production emission site
 * was opened and its key set read. THE DISTINCT KEY UNION WAS THE FROZEN 34,
 * BYTE-FOR-BYTE — no key added, no key dropped — so the contract handed to task08
 * stood as is. That RESULT is durable; the MEASUREMENT behind it is not — the engine
 * moved to the `fulcrum` crate at PR #158, so `grep 'details: Some(json' src-tauri/`
 * returns ZERO hits here and a reader CANNOT re-run this census from this checkout.
 *
 * ONE key has entered since, and it is a live wire change recorded rather than a
 * silent edit: `calls`, the codemode nested-call list C2 emits on the parent
 * `ToolResult` (`details.calls`) and `src/components/CodemodeCard.tsx` reads. The
 * list is therefore the frozen 34 PLUS `calls` = 35, and the Part-2b reader union
 * and the Part-2c spanning set both gained it (the card is a named reader of it).
 *
 * FOUR MORE have entered since, and they are the same kind of event — recorded,
 * never silently edited in: the issue #180 D2 task seam's four `details` keys
 * (`board`, `task`, `moveOutcome`, `artifactMeta`), read off their producer rather
 * than from a plan. AS OF ADR 0102 / issue #183 D1 THE PRODUCER MOVED: those four
 * payloads are emitted by the DESKTOP's host-tool executors
 * (`src-tauri/src/agent/host_tools/exec.rs`), not by the crate — F3 deleted the
 * crate's seven task arms, and the specs and executors came here. The four KEYS and
 * their PAYLOAD SHAPES are unchanged by that move, and that is the contract: the
 * citations below name the producing function by CONTENT and never by line number,
 * because the line numbers move with the file. The Rust-side half of the byte-identity
 * claim is pinned in `src-tauri/src/agent/host_tools/tests/shape.rs`, which asserts
 * each payload's EXACT key set against the Part-3 fixtures below. The list is the
 * frozen 34 PLUS `calls` PLUS the four D2 task keys = 39. Unlike `calls` these are
 * producer keys NO TS reader names, so all four went to Part 2c's exception table
 * with a reason and to Part 3 with a fixture group, and the Part-2b reader union was
 * UNCHANGED at 25 AT THAT TIME (it stands at 26 now — `provider` joined it later, on
 * the `provider` entry below; this sentence is the historical record of the D2 wave,
 * not the current count). `task` needed a decision worth stating: the reader union already
 * carries that spelling, but as a subagent ENTRY field (`results[i].task`), a
 * different frame — so it is unread-by-name on the envelope and NOT spanning. See
 * `ENVELOPE_READER_FIELDS`.
 *
 * AND ONE MORE, on the same recorded-not-silently-edited terms: `advanceAdvice`, the
 * launch instruction the mark-done node signal adds to `mark_done`'s answer
 * (`agent/host_tools/exec/session.rs`, the `to_details("advanceAdvice", …)` arm). The
 * tuple is therefore the frozen 34 PLUS `calls` PLUS the four D2 task keys PLUS
 * `advanceAdvice` = **40**. It follows the D2 four in every respect: a producer key
 * NO TS reader names by name (the settle-handler that will consume it reads it off a
 * tool result's `rawOutput`, not through a `READERS`-walk function, so a
 * `LIVE_READER_READS` entry would be a lie the reader walk could not corroborate), so
 * it went to Part 2c with a reason and to Part 3 with a fixture group of its TEN
 * keys, and the Part-2b reader union was UNCHANGED at 25 AT THAT TIME (the same
 * later move — `provider` joining it — took it to the 26 it is now; see the entry
 * directly below, which is the sentence that carries the current count).
 *
 * NO KEY HAS ENTERED SINCE — the tuple stands at 40 — but ONE KEY MOVED, and the
 * split rule says a move is exactly what these lists are for: `provider` (web_search,
 * `web/tools.rs:183`) was filed here as "provenance, dumped" and it is now READ.
 * `src/lib/toolOutput.ts`'s `searchProviderOf` names `details.provider` and the
 * `ToolCallCard` header renders the id as the row's trailing-metadata badge, so the
 * user can tell `brave` from `keenable` — the distinction `keenable-search-known-gaps`
 * §2 turns on, where a free brave `429` fails over into a metered per-credit API and
 * nothing used to say so. `provider` therefore left Part 2c's exception table,
 * joined `LIVE_READER_READS` and `READER_UNION_FIELDS`, and became the SIXTH spanning
 * key: the producer tuple is UNCHANGED at 40 (`expect(PRODUCER_KEYS.length).toBe(40)`
 * still holds — no producer key was added, one was MOVED) and the Part-2b reader union
 * is now 26. Its evidence region is `TOOL_CALL_CARD_EVIDENCE`.
 *
 * AND ONE MORE, on the same recorded-not-silently-edited terms: the context-controls
 * Task 3 bounded-read contract (`crates/archimedes-codes-harness-coding`'s
 * `tools/exec/read_windows.rs`) adds FIVE keys to the `read` tool's text-details
 * envelope — `offset`, `lines_read`, `total_lines`, `next_offset`, and
 * `was_truncated` — while `lines` keeps its existing meaning (the number of
 * RETURNED lines) and the binary-image arm keeps its `{path, lines}` shape. The
 * tuple is therefore the frozen 40 PLUS those five = **45**. Each new key went to
 * Part 2c's exception table with a reason (no TS reader names any of them; they
 * ride `normalizeToolOutput`'s JSON dump) and to Part 3 with a fixture group that
 * spells the text arm's full key set, while the image arm keeps its own
 * `{path, lines}` group. The Part-2b reader union is UNCHANGED at 26 — no reader
 * was added, so nothing moved into `LIVE_READER_READS`.
 *
 * THE HOLE THIS ENTRY EXPOSES, recorded because it is the more important finding.
 * Nothing in this file reddened when the producer started emitting `advanceAdvice`.
 * That is not a defect in the four guards as written — each does what it claims — it
 * is that NONE of them reads a producer. Both cross-pins run between two HAND-MADE
 * TS lists (`PRODUCER_KEYS` ↔ the Part-3 fixtures) and the third cross-pin runs
 * between `PRODUCER_KEYS` and the reader walk over `src/lib/*.ts`; no assertion
 * anywhere enumerates what the Rust emitters actually emit. A key that appears on the
 * WIRE and not in `PRODUCER_KEYS` is therefore invisible to every one of them, and
 * the four guards stay green — as they did, measured, for the whole of this feature's
 * first wave. See the follow-ups record: a wire-contract guard that silently ignores a
 * new key is the "looks configured, does nothing" shape, and the reverse direction
 * (every key a producer emits must appear in the list) has no owner here. What DOES
 * catch the omission today is one hop away and belongs to a different file:
 * `shape.rs`'s `every_details_payload_key_set_matches_the_frozen_frontend_fixtures`
 * asserts each payload's EXACT key set against literals copied from the fixtures
 * below, so a RENAME or an ADDITION inside `advanceAdvice` reddens Rust-side — but
 * only because a person wrote those literals by hand at the same time, and a key
 * nobody copies into that file has no such pin.
 *
 * ONE number in the plan's census TEXT has since drifted, and it is a SITE count,
 * not a key: the plan counts 39 emission sites (28 `details: Some` + 11
 * `ok_text(.., Some(..))`); the tree at this HEAD carries **38** (27 + 11). The
 * whole difference is `interactive/mod.rs`'s `sudo_exec` arms (that module is now
 * in the `fulcrum` engine crate, not `src-tauri/`), which PR #137 collapsed from 8
 * to 7 (the `format!("timed out after …")` and `format!("command failed with exit
 * code {}")` error arms became ONE arm carrying a classifier-supplied `error`), and
 * changed the three pre-flight arms' `exitCode: -1` to `exitCode: null`. Both are
 * VALUE changes inside already-listed keys: no key entered or left the vocabulary,
 * so the frozen list is untouched and nothing moved between the annotated lists.
 * The Part-3 sudo fixtures follow the CURRENT 7 arms, tree-first.
 *
 * Part 3 also corrected its own transcription against the tree: the plan's register
 * sketch writes the todo group as `{operation,todos{,error}}` and the web group as
 * `{responseId,url,title,wordCount,status,extractor,truncated,renderer?,rendererNote?}`
 * — the braces are the plan's shorthand for OPTIONAL, not wire keys. The fixtures
 * spell the real serialised shapes (the engine's `TodoItem` omits an absent
 * `description`; a web-search item omits `publishedDate`; an `ask` result omits `description` and
 * `custom`; `renderer`/`rendererNote` appear only when the renderer ran).
 *
 * ---------------------------------------------------------------------------
 * THE VACUITY GUARDS (the repo's census pattern — `childproc.rs:754`)
 * ---------------------------------------------------------------------------
 *
 * A registry test that passes because it found nothing is a FAILURE, not a pass.
 * `childproc.rs` names the disease: "the census is BLIND: it found {constructors}
 * … while scanning {files} … every invariant below would be vacuous". Four guards
 * run before and inside the vocabulary assertions, and each fails LOUDLY when its
 * input disappears:
 *
 *  1. the reader walk must FIND every named reader function BY NAME in its named
 *     file, and every one must CONTRIBUTE at least one field read — a reader whose
 *     accessor idioms drifted out of the matcher list reddens the walk instead of
 *     silently contributing zero keys;
 *  2. the collected key sets must be NON-EMPTY: the envelope-frame reader set, and
 *     `PRODUCER_KEYS`;
 *  3. `PRODUCER_KEYS`' `as const` TYPE must stay exactly the frozen 54-name tuple
 *     (`FROZEN_TUPLE_PIN`) — a dropped, added or reordered key, or a collapse to
 *     `string[]`, fails `pnpm build` (tsc typechecks test files) rather than
 *     shrinking the contract silently;
 *  4. every `PRODUCER_KEYS` key must appear in ≥1 Part-3 fixture group — the Part-1
 *     list and the Part-3 fixture table are two copies of ONE agreement and are
 *     cross-pinned, so a key added to one and not the other reddens.
 */

// Node's `fs` through a COMPUTED specifier — this app ships no `@types/node`, so
// a bare `import "node:fs"` does not typecheck. The idiom `tauriBoundary.test.ts`,
// `tauriBarrel.test.ts` and `themeTokens.test.ts` use.
const NODE_FS = "node:" + "fs";
const { readFileSync } = (await import(NODE_FS)) as {
  readFileSync: (path: string, encoding: string) => string;
};

/** Strip comments before scanning: a doc-comment that MENTIONS `details.error` is
 *  prose about the wire, not a read of it. `tauriBoundary.test.ts` records being
 *  bitten by exactly this — a comment naming a symbol reads as a consumer to a
 *  regex. */
const stripJsComments = (source: string): string =>
  source
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .filter((line) => !/^\s*\/\//.test(line))
    .join("\n");

// ─────────────────────────────────────────────────────────────────────────────
// PART 1 — THE LIVE PRODUCER KEY UNION (the shared list task08 copies verbatim)
// ─────────────────────────────────────────────────────────────────────────────
//
// Task08 owns the Rust-side enumeration; this TS copy exists so that BOTH
// failure modes fail the same test: a producer key no reader ever reads (it must
// appear in Part 2c's annotated exception list with a reason) and a reader field
// no producer emits (it must appear in Part 2b's legacy envelope, likewise with a
// reason). Copy byte-for-byte.

// THE details wire vocabulary — producer side. 54 keys (the frozen 34 below,
// plus `calls`, the codemode nested-call list, plus the FOUR keys issue #180's D2
// task seam adds — `board`, `task`, `moveOutcome`, `artifactMeta` — plus
// `advanceAdvice`, the launch instruction the mark-done node signal adds to
// `mark_done`'s answer, plus FIVE keys the context-controls Task 3 bounded read
// adds to the text-details envelope — `offset`, `lines_read`, `total_lines`,
// `next_offset`, `was_truncated` — plus SIX keys the context-controls Task 4
// saved-output receipt adds to the bash / find / grep details envelopes —
// `saved`, `saved_path`, `saved_bytes`, `capture_truncated`,
// `search_truncated`, `save_failed`). Re-derived from
// the tree ONCE at plan time (vet round 2) by enumerating EVERY production
// `details: Some(json!({...}))` / `ok_text(.., Some(json!))` site — 39 sites, 7
// files, the tree as it stood THEN; that enumeration now belongs to the `fulcrum`
// engine crate, so it is not re-runnable from this checkout. FROZEN here. task08
// (Wave 3, Rust) owns the Rust-side enumeration and copies THIS literal verbatim.
// Any edit must move a key between Live and legacy-envelope, never silently add it.
//
// READ THAT LAST SENTENCE WITH THE GUARD'S REAL SCOPE IN MIND. "Never silently add
// it" is a rule about THIS list, and nothing in this file can enforce it against the
// producers: no assertion here reads a Rust emitter, so a key that appears on the
// WIRE first and in this list never is invisible to all four guards. That is exactly
// how `advanceAdvice` arrived — emitted by `exec/session.rs`, absent from here, and
// green — and it is why its entry records the hole in prose above rather than only
// the key. The reverse direction (enumerate what the producers emit, demand this list
// cover it) has no owner in this file; the follow-ups record carries it.
const PRODUCER_KEYS = [
  "advanceAdvice", "artifactMeta", "board", "bytes", "calls", "cancelled",
  "capture_truncated", "command", "customInput", "description", "diff", "dir",
  "entries", "error", "exitCode", "extractor", "lines", "lines_read", "matches",
  "moveOutcome", "next_offset", "occurrences", "offset", "operation", "path",
  "provider", "reason", "renderer", "rendererNote", "responseId", "resultCount",
  "results", "save_failed", "saved", "saved_bytes", "saved_path", "scope",
  "search_truncated", "sessionHistory", "sessionWorktree", "sessionWorktrees",
  "skill", "skills", "status", "stderr", "stdout", "task",
  "title", "todos", "total_lines", "truncated", "url", "was_truncated",
  "wordCount",
] as const;

type ProducerKey = (typeof PRODUCER_KEYS)[number];

/** The compile-time half of vacuity guard 3. `PRODUCER_KEYS` is a 54-element
 *  `as const` tuple and must STAY one: this alias spells the frozen 54 names in
 *  the frozen order, and `FROZEN_TUPLE_PIN` is only assignable to `true` while the
 *  two types are mutually assignable. Drop a key, add a key, reorder, or widen the
 *  const to `string[]` and `pnpm build` fails HERE — the contract cannot shrink
 *  silently. (The 54 names are spelled a second time on purpose: this is the
 *  tamper seal on the copy above, not a second consumer of it.)
 *
 *  The session-tools feature grew it from 51 to 54 — `sessionHistory`,
 *  `sessionWorktree`, and `sessionWorktrees`, the structured row payloads returned
 *  by `get_session_history`, `create_session_worktree`, and
 *  `list_session_worktrees`. Each key has a Part-2c reason and a Part-3 fixture
 *  group, landed in the same commit as its producer.
 *  The context-controls Task 4 saved-output receipt grew it from 45 to 51 —
 *  `saved`, `saved_path`, `saved_bytes`, `capture_truncated`,
 *  `search_truncated`, and `save_failed`, the receipt metadata
 *  `tools/exec/saved_outputs.rs`'s `save_or_receipt` merges into the bash /
 *  find / grep details envelopes. `truncated` keeps its existing meaning
 *  (capture/search truncation) and is NOT overloaded. Each new key went to
 *  Part 2c's exception table with a reason and to Part 3 with a fixture group
 *  spelling the full key set, landed in the same commit as the producer.
 *
 *  The context-controls Task 3 bounded read grew it from 40 to 45 — `offset`,
 *  `lines_read`, `total_lines`, `next_offset` and `was_truncated`, the continuation
 *  metadata `tools/exec/read_windows.rs`'s `window_details` adds to the `read`
 *  tool's text-details envelope. Same sanctioned shape as the D2 four: a Part-2c
 *  reason AND a Part-3 fixture group spelling the text arm's full key set, landed
 *  in the same commit as the producer. `lines` keeps its existing meaning (the
 *  returned line count) and the binary-image arm keeps its `{path, lines}` shape.
 *
 *  Issue #180 D2 grew this tuple from 35 to 39 — `artifactMeta`, `board`,
 *  `moveOutcome` and `task`, the four keys the seven board/artifact verbs emit.
 *  Those arms live in the DESKTOP's `agent/host_tools/exec.rs` since ADR 0102 /
 *  issue #183 D1 (the crate's copy was deleted in F3); cited by function below,
 *  never by line. That is a live wire change
 *  RECORDED here, not a silent edit: each key also gained a Part-2c reason and a
 *  Part-3 fixture group, which is the sanctioned shape (the `calls` precedent).
 *
 *  The mark-done node signal grew it from 39 to 40 — `advanceAdvice`, the launch
 *  instruction `mark_done` answers with, emitted by the DESKTOP's
 *  `agent/host_tools/exec/session.rs` (`to_details("advanceAdvice", &advice)`). Same
 *  sanctioned shape as the D2 four and as `calls`: a Part-2c reason AND a Part-3
 *  fixture group spelling all TEN wire keys, landed in the same commit as the
 *  producer. What is NOT the same, and is recorded rather than smoothed over: the
 *  D2 four entered this list because a person was enumerating producers; this one
 *  entered because a reviewer noticed the producer had already shipped without it.
 *  No guard in this file would have noticed. See §THE HOLE THIS ENTRY EXPOSES. */
type FrozenProducerTuple = readonly [
  "advanceAdvice", "artifactMeta", "board", "bytes", "calls", "cancelled",
  "capture_truncated", "command", "customInput", "description", "diff", "dir",
  "entries", "error", "exitCode", "extractor", "lines", "lines_read", "matches",
  "moveOutcome", "next_offset", "occurrences", "offset", "operation", "path",
  "provider", "reason", "renderer", "rendererNote", "responseId", "resultCount",
  "results", "save_failed", "saved", "saved_bytes", "saved_path", "scope",
  "search_truncated", "sessionHistory", "sessionWorktree", "sessionWorktrees",
  "skill", "skills", "status", "stderr", "stdout", "task",
  "title", "todos", "total_lines", "truncated", "url", "was_truncated",
  "wordCount",
];

type AssertEqual<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;

/** Typed `true` ONLY while `typeof PRODUCER_KEYS` is exactly the frozen tuple (see
 *  `FrozenProducerTuple`). Read at runtime by the vacuity guard so `pnpm test`
 *  exercises it too; the compiler already rejected this file if it is not `true`. */
const FROZEN_TUPLE_PIN: AssertEqual<typeof PRODUCER_KEYS, FrozenProducerTuple> = true;

// ─────────────────────────────────────────────────────────────────────────────
// PART 2 — THE READER SIDE, IN TWO ANNOTATED COLUMNS
// ─────────────────────────────────────────────────────────────────────────────
//
// THREE FRAMES are in play and the walk keeps them apart, because conflating them
// is how a registry starts lying:
//
//   • the TOOL-RESULT frame — `{content, details}` (`result.content`,
//     `result.details`). Not part of the `details` vocabulary; it is the frame
//     AROUND it. Kept in its own column so the 26-field union stays clean.
//   • the DETAILS frame — the envelope the producers emit, and one of its
//     per-subagent ENTRIES (`details.progress[i]`, `details.results[i]`). Reads
//     here are what the 26-field reader union enumerates.
//   • the RAW-INPUT frame — the tool call's own `rawInput` (`summarizeToolCall`).
//     Its field names (`command`, `path`, `url`, `operation`, …) collide with
//     producer keys while being a DIFFERENT frame, so they are never counted as
//     reads of `details`. That distinction is what makes the Part-2c set
//     difference honest: `details.command` is unread by TS even though
//     `rawInput.command` is read every time a bash card renders.
//
// The walk is deliberately small: it reads ONLY the files that own the named
// reader functions, and only the declaration region of each named function. It is
// not a whole-tree scanner and does not need to be — the plan NAMES the readers,
// so the census is "did we visit these eight functions and what did we collect",
// which is exactly the question the vacuity guard has to be able to answer.

const TOOL_OUTPUT = "src/lib/toolOutput.ts";
const SUBAGENT_ACTIVITY = "src/lib/subagentActivity.ts";
const CARD = "src/components/SubagentDelegatingCard.tsx";

/** One named reader: the file that owns it, and the accessor idioms to collect.
 *  `envelope` collects reads of the DETAILS frame / its entries — the columns the
 *  26-field union enumerates. `resultFrame` and `inputFrame` are the other two
 *  frames, collected so the "did this reader contribute anything at all" guard can
 *  be answered honestly for a reader that legitimately reads no `details` field. */
type ReaderSpec = {
  readonly name: string;
  readonly file: string;
  readonly why: string;
  readonly envelope: readonly string[];
  readonly resultFrame?: readonly string[];
  readonly inputFrame?: readonly string[];
  /** Helper-call patterns whose string argument IS a field read (a reader that
   *  hides its key behind `str("path")` or `asEntries("progress")` still reads it,
   *  and a walk that missed those would under-collect). */
  readonly envelopeHelpers?: readonly RegExp[];
  readonly inputHelpers?: readonly RegExp[];
};

const READERS: readonly ReaderSpec[] = [
  {
    name: "summarizeToolCall",
    file: TOOL_OUTPUT,
    why: "the header line — reads rawInput ONLY (never `details`)",
    envelope: [],
    inputFrame: ["(?<![\\w$.])input"],
    inputHelpers: [/str\(\s*"([A-Za-z_$][\w$]*)"\s*\)/g],
  },
  {
    name: "normalizeToolOutput",
    file: TOOL_OUTPUT,
    why: "the display text — reads the tool-result frame's `details` as ONE opaque value (a JSON dump, or the subagent summary) and never addresses a key inside it",
    envelope: [],
    resultFrame: ["(?<![\\w$.])result"],
  },
  {
    name: "failureText",
    file: TOOL_OUTPUT,
    why: "the failure tooltip — the one reader that names a `details` key: `error`",
    envelope: ["(?<![\\w$.])details", "\\(\\s*details\\b[^)]*\\)"],
    resultFrame: ["(?<![\\w$.])result"],
  },
  {
    name: "subagentActivityLine",
    file: TOOL_OUTPUT,
    why: "one subagent's activity line, from ONE envelope entry",
    envelope: ["(?<![\\w$.])e"],
  },
  {
    name: "summarizeSubagentDetails",
    file: TOOL_OUTPUT,
    why: "the envelope summary — picks `progress`/`results` and renders their entries (module-private on purpose: it is reached through normalizeToolOutput)",
    envelope: ["(?<![\\w$.])d", "(?<![\\w$.])e", "(?<![\\w$.])p"],
    envelopeHelpers: [/asEntries\(\s*"([A-Za-z_$][\w$]*)"\s*\)/g],
  },
  {
    name: "summarizeSubagentFor",
    file: TOOL_OUTPUT,
    why: "one subagent's block — filters the envelope entries by childSessionId / task",
    envelope: ["(?<![\\w$.])d", "(?<![\\w$.])x"],
    envelopeHelpers: [/pick\(\s*"([A-Za-z_$][\w$]*)"\s*\)/g],
  },
  {
    name: "extractTargetInfo",
    file: SUBAGENT_ACTIVITY,
    why: "the card's envelope hand-off — reads details.progress / details.results and their entries' task / childSessionId",
    envelope: ["(?<![\\w$.])details", "(?<![\\w$.])p", "(?<![\\w$.])r"],
    inputFrame: ["(?<![\\w$.])input", "(?<![\\w$.])obj"],
  },
  {
    name: "getActivityDisplay",
    file: SUBAGENT_ACTIVITY,
    why: "the card's third line — reads the envelope entries handed to it through the card's ActivityRow",
    envelope: ["(?<![\\w$.])p", "(?<![\\w$.])r"],
    resultFrame: ["(?<![\\w$.])row"],
  },
];

/** The card's own envelope reads. It is READ-ONLY evidence here (not a "reader
 *  function" the plan names), but it is the LIVE production consumer of the legacy
 *  envelope — the `usage` / `progressSummary` cost line — so a walk that ignored it
 *  would report those fields as unread and make a producer-side deletion look free.
 *  The region runs `childDurationMs` … `hasRunning`: the row builder AND the
 *  elapsed-time helper `SubagentRow` now calls. A previous commit lifted that one
 *  branch structure OUT of the row body into a module-private top-level function
 *  shared by TWO sites (the collapsed header's clock segment and the expanded
 *  row's metadata chip — one derivation, so the two cannot drift), moving the
 *  `result?.progressSummary?.durationMs` read with it. Left anchored at the row,
 *  the window would start BELOW that helper and report `durationMs` unread — a
 *  TRUNCATED-evidence failure, not a missing read. `from` therefore names the
 *  EARLIEST function the reads live in; the `to` end is unchanged. */
const CARD_EVIDENCE = {
  file: CARD,
  from: "function childDurationMs(",
  to: "const hasRunning =",
  prefixes: ["(?<![\\w$.])progress", "(?<![\\w$.])result", "(?<![\\w$.])p", "(?<![\\w$.])r"],
};

/** The `CodemodeCard`'s `details` read — the same evidence mechanism applied to
 *  the SECOND card, which is a component and therefore cannot join `READERS`
 *  (the walk matches `function <name>(`, and a component is `export default
 *  function CodemodeCard({`, with the read sitting in the component BODY rather
 *  than in a named helper the plan could name).
 *
 *  The prefix collects `details`-accessed keys ONLY. The element reads
 *  (`element.toolCallId` / `.toolName` / `.status`) and the `calls.reduce(…)`
 *  machinery are reads off the ELEMENTS and the local variable, not off the
 *  DETAILS frame, so a bare `e`/`element`/`calls` prefix would leak
 *  `toolCallId`, `reduce`, `map`, `values` into `READER_ENVELOPE_KEYS` and redden
 *  Part 2b's "no unannotated envelope key" check. A `details`-only prefix over
 *  the row-derivation region captures exactly the ONE frame key `calls`. */
const CODEMODE_CARD = "src/components/CodemodeCard.tsx";
const CODEMODE_CARD_EVIDENCE = {
  file: CODEMODE_CARD,
  from: "const calls =",
  to: "const rows =",
  prefixes: ["(?<![\\w$.])details"],
};

/** The `ToolCallCard` header's `details` read — the Search engine that answered
 *  a `web_search`, rendered as the row's trailing-metadata badge.
 *
 *  Its own evidence region for the reason `CODEMODE_CARD_EVIDENCE` states: the
 *  `READERS` walk matches `function <name>(` and the badge is rendered by a
 *  COMPONENT (`ToolCallCardHeader`), which cannot join `READERS`. The read
 *  itself sits one level down, in `searchProviderOf` — the exported reader the
 *  header calls — so the region is that function's declaration region in
 *  `toolOutput.ts` and the pair below is labelled with the function's name,
 *  which is the thing the region actually corroborates.
 *
 *  The prefix collects `details`-accessed keys ONLY, and the lookbehind keeps
 *  `result.details` (the TOOL-RESULT frame, not the details frame) out of the
 *  collection, exactly as `failureText`'s does. Over this region that captures
 *  the ONE frame key `provider` — nothing else in the function touches
 *  `details.`. */
const TOOL_CALL_CARD_EVIDENCE = {
  file: TOOL_OUTPUT,
  from: "export function searchProviderOf(",
  to: "export function failureText(",
  prefixes: ["(?<![\\w$.])details"],
};

/** One declaration region: from the named declaration to the NEXT top-level one.
 *  Cheaper and steadier than brace-matching, and it cannot bleed into a sibling
 *  function — which matters, because a bleed would credit a reader with keys it
 *  never reads. */
function declarationRegion(source: string, name: string): string | undefined {
  const start = new RegExp("^(?:export )?(?:async )?function " + name + "\\(", "m").exec(
    source,
  );
  if (!start) return undefined;
  const rest = source.slice(start.index + start[0].length);
  const next = /\n(?:export )?(?:async )?(?:function|const|let|interface|type|class|enum) /.exec(
    rest,
  );
  return source.slice(
    start.index,
    start.index + start[0].length + (next ? next.index : rest.length),
  );
}

/** Collect the field names each accessor idiom reaches, dot AND bracket form. */
function collect(text: string, prefixes: readonly string[], helpers: readonly RegExp[] = []): Set<string> {
  const keys = new Set<string>();
  for (const prefix of prefixes) {
    const dotted = new RegExp(prefix + "\\s*\\??\\.\\s*([A-Za-z_$][\\w$]*)", "g");
    let m: RegExpExecArray | null;
    while ((m = dotted.exec(text))) keys.add(m[1]);
    const bracketed = new RegExp(prefix + "\\s*\\??\\[\\s*[\"']([A-Za-z_$][\\w$]*)[\"']\\s*\\]", "g");
    while ((m = bracketed.exec(text))) keys.add(m[1]);
  }
  for (const helper of helpers) {
    const rx = new RegExp(helper.source, helper.flags.includes("g") ? helper.flags : helper.flags + "g");
    let m: RegExpExecArray | null;
    while ((m = rx.exec(text))) keys.add(m[1]);
  }
  return keys;
}

type WalkRow = {
  readonly reader: string;
  readonly file: string;
  readonly envelope: string[];
  readonly resultFrame: string[];
  readonly inputFrame: string[];
};

/** The walk, run ONCE at module load so every `it` below reads the same
 *  measurement and a `pnpm test` of this file alone reruns the census. */
const walk: readonly WalkRow[] = READERS.map((reader) => {
  const source = stripJsComments(readFileSync(reader.file, "utf8"));
  const region = declarationRegion(source, reader.name);
  if (region === undefined) {
    // Throwing here is guard 1's BY-NAME half: a renamed or deleted reader cannot
    // quietly drop out of the census.
    throw new Error(
      `the reader walk is BLIND for ${reader.name}: no \`function ${reader.name}(\` declaration ` +
        `found in ${reader.file} — the census named it as a reader, so either it was renamed ` +
        `(update the name here AND the lists below) or the file moved`,
    );
  }
  return {
    reader: reader.name,
    file: reader.file,
    envelope: [...collect(region, reader.envelope, reader.envelopeHelpers)].sort(),
    resultFrame: [...collect(region, reader.resultFrame ?? [])].sort(),
    inputFrame: [...collect(region, reader.inputFrame ?? [], reader.inputHelpers ?? [])].sort(),
  };
});

const cardSource = stripJsComments(readFileSync(CARD_EVIDENCE.file, "utf8"));
const cardFrom = cardSource.indexOf(CARD_EVIDENCE.from);
const cardTo = cardSource.indexOf(CARD_EVIDENCE.to, cardFrom);
if (cardFrom < 0 || cardTo < 0) {
  throw new Error(
    `the card evidence region is BLIND: could not locate "${CARD_EVIDENCE.from}" .. "${CARD_EVIDENCE.to}" ` +
      `in ${CARD_EVIDENCE.file} — the region's anchor function was renamed or a read ` +
      `moved above it, so the legacy-envelope reads below are unverified`,
  );
}
const CARD_READS = new Set([...collect(cardSource.slice(cardFrom, cardTo), CARD_EVIDENCE.prefixes)].sort());

const codemodeCardSource = stripJsComments(readFileSync(CODEMODE_CARD_EVIDENCE.file, "utf8"));
const codemodeCardFrom = codemodeCardSource.indexOf(CODEMODE_CARD_EVIDENCE.from);
const codemodeCardTo = codemodeCardSource.indexOf(CODEMODE_CARD_EVIDENCE.to, codemodeCardFrom);
if (codemodeCardFrom < 0 || codemodeCardTo < 0) {
  throw new Error(
    `the codemode card evidence region is BLIND: could not locate "${CODEMODE_CARD_EVIDENCE.from}" .. ` +
      `"${CODEMODE_CARD_EVIDENCE.to}" in ${CODEMODE_CARD_EVIDENCE.file} — the row derivation was renamed, ` +
      `so the \`details.calls\` read the registry credits the CodemodeCard with is unverified`,
  );
}
const CODEMODE_CARD_READS = new Set(
  [...collect(codemodeCardSource.slice(codemodeCardFrom, codemodeCardTo), CODEMODE_CARD_EVIDENCE.prefixes)].sort(),
);

const toolCallCardSource = stripJsComments(readFileSync(TOOL_CALL_CARD_EVIDENCE.file, "utf8"));
const toolCallCardFrom = toolCallCardSource.indexOf(TOOL_CALL_CARD_EVIDENCE.from);
const toolCallCardTo = toolCallCardSource.indexOf(TOOL_CALL_CARD_EVIDENCE.to, toolCallCardFrom);
if (toolCallCardFrom < 0 || toolCallCardTo < 0) {
  throw new Error(
    `the tool-call-card evidence region is BLIND: could not locate "${TOOL_CALL_CARD_EVIDENCE.from}" .. ` +
      `"${TOOL_CALL_CARD_EVIDENCE.to}" in ${TOOL_CALL_CARD_EVIDENCE.file} — the search-provider reader was renamed, ` +
      `so the \`details.provider\` read the registry credits the ToolCallCard header with is unverified`,
  );
}
const TOOL_CALL_CARD_READS = new Set(
  [...collect(toolCallCardSource.slice(toolCallCardFrom, toolCallCardTo), TOOL_CALL_CARD_EVIDENCE.prefixes)].sort(),
);

/** Everything the readers read off the DETAILS frame or its entries — the set the
 *  26-field union must account for. Both cards' reads are included: they are live
 *  production code, and excluding them would understate the reader side. */
const READER_ENVELOPE_KEYS = new Set<string>([
  ...walk.flatMap((row) => row.envelope),
  ...CARD_READS,
  ...CODEMODE_CARD_READS,
  ...TOOL_CALL_CARD_READS,
]);

/** Part 2a — the LIVE reader reads, as `reader → key` pairs the walk must find.
 *  Enumerated against the producer list rather than restated as prose: the
 *  assertion below fails if any of these stops being a real read, so the register
 *  cannot rot into a comment. */
const LIVE_READER_READS: readonly string[] = [
  // `error` — the one fully-live key: emitted by the web/todo/sudo error arms and
  // read by name on the TS side.
  "failureText → error",
  "subagentActivityLine → error",
  "getActivityDisplay → error",
  // `status` — emitted by fetch_content's details (web/tools.rs:322) AND carried
  // by the persisted envelope entries; read on the envelope frame.
  "subagentActivityLine → status",
  // `exitCode` — emitted by bash.rs:427 and the sudo arms; read off the final
  // `results` entry (the terminal-state rule).
  "subagentActivityLine → exitCode",
  "getActivityDisplay → exitCode",
  // `results` — emitted by web_search (web/tools.rs:183) and `ask`
  // (harness/ask.rs:336-340); on the envelope it is ALSO the subagent list, and
  // both meanings are read.
  "summarizeSubagentDetails → results",
  "summarizeSubagentFor → results",
  "extractTargetInfo → results",
  // `calls` — emitted by codemode (C2's parent `ToolResult` details) and read by
  // name on the TS side: the `CodemodeCard`'s row derivation reads
  // `details.calls` and nothing else off the details frame.
  "CodemodeCard → calls",
  // `provider` — emitted by web_search (web/tools.rs:183) and read by name on
  // the TS side: `searchProviderOf` reads `details.provider` and nothing else
  // off the details frame, and its only consumer is the `ToolCallCard` header's
  // trailing-metadata badge (which is why the read is credited to the reader
  // the region brackets, not to the component).
  "searchProviderOf → provider",
];

/** Part 2b — the LEGACY ENVELOPE. Exactly the fields the TS reader reads that NO
 *  current producer emits (the split rule). Five keys, nothing else.
 *
 *  "Legacy" here means **wire-for-UI-but-read-with-no-current-producer** — it is
 *  NOT "dead code" and NOT "a name only TS uses". Every member below feeds live
 *  production rendering, and the persisted transcript rows still carry them, which
 *  is why they cannot simply be deleted: `SubagentDelegatingCard.test.tsx`
 *  (:219–229, 363–370, 387–394, 462–470, 500–508, 674–684, 703–712) still hands the
 *  card these envelopes by hand, and that is the persisted-row contract.
 *
 *  Nested reads count against the WHOLE key and never as new keys: `usage.input`,
 *  `usage.output`, `usage.cost` are `usage`; `progressSummary.tokens`,
 *  `progressSummary.durationMs`, `progressSummary.toolCount` are `progressSummary`
 *  (`SubagentDelegatingCard.tsx:285–288, 341, 350, 355`). */
const LEGACY_ENVELOPE_FIELDS: readonly { key: string; why: string }[] = [
  {
    key: "progress",
    why: "the live subagent progress envelope the older detail stream carried; read by the card's whole child-linking chain (agent/model/status/tokens/cost/percent/toolCount/durationMs), by extractTargetInfo, by summarizeSubagentDetails/For and by getActivityDisplay — no current Rust producer emits `progress`",
  },
  {
    key: "childSessionId",
    why: "the envelope's per-result link to the child session (RawResultItem.childSessionId); it is how the card resolves a row to a live Subagent entry (SubagentDelegatingCard.tsx:172,226,231) and how summarizeSubagentFor filters — the `subagent` tool emits no `details` at all, so no producer emits it",
  },
  {
    key: "finalOutput",
    why: "the terminal output line of the older per-result envelope (RawResultItem.finalOutput); read by subagentActivityLine's exitCode arm and by getActivityDisplay's result fallback — no producer emits it",
  },
  {
    key: "usage",
    why: "the older per-result cost shape {input, output, cost}; it is one arm of the card's token chain (SubagentDelegatingCard.tsx:285–286) and of its money chain (:341) — no producer emits `usage` (and the three members RawResultItem used to also declare, cacheRead/cacheWrite/turns, were read by nobody and are deleted)",
  },
  {
    key: "progressSummary",
    why: "the older per-result roll-up {tokens, durationMs, toolCount}; it is one arm of the card's token/toolCount/duration chains (:288, :350, :355) — no producer emits it",
  },
];

/** Part 2b — the ENVELOPE ENTRY fields: the keys read off a `progress` /
 *  `results` ENTRY, i.e. nested inside one of the two legacy containers. The plan's
 *  own rule files these under their container ("nested reads count against the
 *  WHOLE, never as new keys"), so they are NOT members of
 *  `LEGACY_ENVELOPE_FIELDS` — that list stays the 5 container-level keys. They
 *  still need a column of their own, because the third column is what makes the
 *  26-field union partition cleanly: without it, 15 real reads sit in neither
 *  annotated list and the "no unattached field" guard would have nothing to check
 *  them against.
 *
 *  `container` names which legacy envelope carries the entry the field is read
 *  from — the reason every one of these has no producer is the same reason its
 *  container has none: the `subagent` tool emits no `details` at all today. */
const ENVELOPE_ENTRY_FIELDS: readonly { key: string; container: string; why: string }[] = [
  { key: "agent", container: "progress + results", why: "the subagent's name — the card's agentCandidate chain (SubagentDelegatingCard.tsx:233–234) and summarizeSubagentDetails' block header" },
  { key: "task", container: "progress + results", why: "the join key of the whole card row derivation, and summarizeSubagentFor's fallback match when a live entry carries no childSessionId" },
  { key: "model", container: "progress + results", why: "the row's model line (SubagentDelegatingCard.tsx:248–249) and cleanModelName's input" },
  { key: "currentTool", container: "progress", why: "the live activity line (subagentActivityLine's running arm, getActivityDisplay's progress fallback)" },
  { key: "currentToolArgs", container: "progress", why: "the argument half of the live activity line" },
  { key: "currentToolStartedAt", container: "progress", why: "the live duration suffix of the activity line" },
  { key: "toolCalls", container: "progress", why: "the last-call glyph + preview line when no currentTool is set" },
  { key: "recentOutput", container: "progress", why: "the last streamed line — the 'what is it working on' line" },
  { key: "output", container: "progress", why: "the whole-stream fallback when recentOutput is empty" },
  { key: "tokens", container: "progress", why: "the first arm of the card's token chain (SubagentDelegatingCard.tsx:280)" },
  { key: "percent", container: "progress", why: "the first arm of the card's context-percentage chain (:308)" },
  { key: "contextPercent", container: "progress", why: "the second arm of the same chain (:309)" },
  { key: "cost", container: "progress", why: "the first arm of the card's money chain (:338) — the issue #107 precedence order" },
  { key: "durationMs", container: "progress", why: "the running row's duration when the store entry carries no startedAt" },
];

/** Part 2b — the 25-field reader union (the grounding report's §3c list minus
 *  the retired `toolCount` card-strip read, plus `calls` — the codemode
 *  nested-call list the `CodemodeCard` reads — plus `provider`, the Search
 *  engine a `web_search` answered with, which the `ToolCallCard` header now
 *  names through `searchProviderOf`). Every member is read by a named reader or
 *  by the card's live chain — the assertion below proves it mechanically instead
 *  of trusting the transcription.
 *
 *  NOT one flat "legacy" bucket: `error`, `status`, `exitCode`, `results`,
 *  `calls` and `provider` are LIVE producer keys the reader ALSO reads (the
 *  spanning keys), and the remaining 19 are envelope-only (25 − 6). The dual
 *  annotation lives in Part 2c's set difference; nothing here carries a naive
 *  "TS-only" flag. */
const READER_UNION_FIELDS = [
  "error", "agent", "task", "status", "model", "currentTool", "currentToolArgs",
  "currentToolStartedAt", "toolCalls", "recentOutput", "output", "progress",
  "results", "childSessionId", "exitCode", "finalOutput", "usage",
  "progressSummary", "tokens", "percent", "contextPercent", "cost", "calls",
  "durationMs", "provider",
] as const;

/** The entry-field spellings, as a literal tuple.
 *
 *  `ENVELOPE_ENTRY_FIELDS` is annotated `{ key: string; … }`, so reading its keys
 *  back gives `string` and would widen the type-level guard below to `never` — a
 *  guard that can never fail is worse than no guard. This tuple is the literal
 *  spelling; the Part-2 assertion checks it against the annotated table on every
 *  run, so the two cannot drift. */
const ENVELOPE_ENTRY_KEYS = [
  "agent", "task", "model", "currentTool", "currentToolArgs",
  "currentToolStartedAt", "toolCalls", "recentOutput", "output", "tokens",
  "percent", "contextPercent", "cost", "durationMs",
] as const;

/** The reader union MINUS the entry fields, as a literal union — the fields read
 *  off the DETAILS ENVELOPE itself, at the depth a producer emits it.
 *
 *  This exists because "spanning" is a claim about a FRAME, not about a NAME. The
 *  file's three-frame rule says a read counts against the frame it is made on,
 *  and its nesting rule says a read off a `progress` / `results` ENTRY counts
 *  against the CONTAINER and never as a key of its own. So an entry field is not
 *  an envelope-level read, and a producer key that happens to share an entry
 *  field's spelling does NOT span: it is emitted on the envelope and consumed
 *  inside an entry, which is two different places on the wire.
 *
 *  `task` (issue #180 D2) is exactly that case, and the reason this is derived
 *  rather than hand-partitioned. The task tools emit `details.task` — a Task-board
 *  ROW (`agent/host_tools/exec.rs`'s `to_details("task", …)`, reached from
 *  `get_task`'s `TaskDetail` arm and from the shared `row_result` helper) — while
 *  the subagent card reads `task` off a `results[i]` /
 *  `progress[i]` ENTRY as that subagent's task description. Same spelling, two
 *  frames, two meanings: the collision `title`, `reason` and `path` already
 *  document for the RAW-INPUT frame, one level deeper. Counting it as spanning
 *  would claim that a card rendering a subagent's task line consumes the task
 *  tools' row payload — false — and would let a producer-side deletion of
 *  `details.task` look safe to a reader of this table. */
type EnvelopeReaderField = Exclude<
  (typeof READER_UNION_FIELDS)[number],
  (typeof ENVELOPE_ENTRY_KEYS)[number]
>;

const ENVELOPE_READER_FIELDS: readonly EnvelopeReaderField[] =
  READER_UNION_FIELDS.filter(
    (f): f is EnvelopeReaderField =>
      !(ENVELOPE_ENTRY_KEYS as readonly string[]).includes(f),
  );

/** Part 2c — the exception list: producer keys the TS side never addresses BY NAME
 *  on the details frame. Its CONTENTS are not hand-enumerated: the assertion
 *  computes `PRODUCER_KEYS` minus the live reader keys at runtime and demands this
 *  map's keys match it exactly, so this table can only ever be a transcription of
 *  the measurement, never an independent claim. What IS hand-written is the reason
 *  per key — and the reason is part of the assertion: an anonymous allowance is not
 *  enough to let a key through.
 *
 *  Almost every reason shares one true mechanism (and says which emitter owns the
 *  key): a non-`subagent` tool's `details` reaches the screen through
 *  `normalizeToolOutput`'s JSON dump, so the key is DISPLAYED as opaque text while
 *  no TS code ever names it. That is a real consumer — it is why "unread" is not
 *  "deletable" — and it is exactly the distinction the registry has to keep.
 *
 *  ONE row does not share it, and says so: `advanceAdvice` is consumed, from a tool
 *  result's `rawOutput`, by a caller outside the two files this walk opens. "The walk
 *  cannot see it" and "nothing reads it" are different claims and the table must not
 *  collapse them — a reason that borrowed the dump sentence to satisfy the length
 *  check would be the looks-configured-does-nothing shape written into the very
 *  column that is supposed to catch it. So the rule the row above states is "no
 *  accessor in `READERS` names it", not "nothing reads it", and where the two differ
 *  the reason says which. */
/** The producer keys that are NOT spanning, computed by the TYPE system as the
 *  same set difference the runtime assertion computes: `Extract` is the type-level
 *  intersection of the two literal unions (the spanning keys) and `Exclude` removes
 *  them. So this alias is derived from the two lists, never hand-spelled, and it
 *  makes the exception table EXHAUSTIVE at compile time: add a producer key without
 *  writing its reason and `pnpm build` names the missing key; write a reason for a
 *  key that no longer exists and it names the extra one. The runtime assertion below
 *  remains the authority — this alias just means a missing reason cannot be
 *  postponed past the build. */
type UnreadProducerKey = Exclude<ProducerKey, Extract<ProducerKey, (typeof ENVELOPE_READER_FIELDS)[number]>>;

const UNREAD_BY_NAME_REASONS: Readonly<Record<UnreadProducerKey, string>> = {
  advanceAdvice: "mark_done (agent/host_tools/exec/session.rs, the `to_details(\"advanceAdvice\", …)` arm) — the launch instruction {advance,stop,destination,reason,maxSteps,ceilingUsd,taskId,spacePath,alreadyLaunched}. UNREAD BY THIS WALK, WHICH IS NOT THE SAME AS UNREAD: the value IS consumed, but from a tool result's `rawOutput` (the transcript frame), and no function in `READERS` — `toolOutput.ts` / `subagentActivity.ts`, the two files this walk opens — names the key, so there is no accessor for the census to find and no envelope-frame field to add to the 26-field union. Entering it as `LIVE_READER_READS` would assert a reader the walk cannot corroborate, which is the lie this table exists to prevent, so it is annotated here on the `moveOutcome`/`task`/`board` precedent instead",
  bytes: "write (fs_tools.rs:121) — shown only inside normalizeToolOutput's JSON dump; the header reads rawInput.path, not details.bytes",
  artifactMeta: "write_artifact (agent/host_tools/exec.rs, the `artifactMeta` envelope) — the host tool's write answer {key,updatedAt,bytes}; no TS card names it, so it rides normalizeToolOutput's JSON dump. D2 deliberately ships NO reader: the artifact chip list comes from the board's `artifactKeys`, not from a tool result",
  board: "list_board (agent/host_tools/exec.rs — both the empty-board and the populated arm) — the host tool's row payload `[{spacePath,number,title,stageSlug,artifactKeys,…}]`; the board UI renders `get_board`, never a tool result, so the rows are dumped as opaque text",
  cancelled: "bash (bash.rs:427) — the cancelled fact is carried to the UI by the tool-call status, not by a details read",
  capture_truncated: "bash (saved_outputs.rs save_or_receipt, merged by exec_bash) — whether the 100 KiB capture ceiling was hit; the saved file then holds only the captured prefix and is never claimed complete. No TS reader names it, so it rides normalizeToolOutput's JSON dump",
  command: "bash/sudo (bash.rs, interactive/mod.rs sudo arms) — the header's `command` comes from RAW INPUT (summarizeToolCall), a different frame; details.command is dumped, never named",
  customInput: "ask (harness/ask.rs:336-340) — always serialised null; the answer card reads the ask REQUEST payload, not the result details",
  description: "ask (harness/ask.rs:336-340) — always serialised null; same reason as customInput",
  diff: "edit (fs_tools.rs:183) — the diff card renders the `diff` Message kind, not the tool result's details",
  dir: "read_skill (skills.rs:162) — the skill's directory is display-only; the boundary is enforced Rust-side",
  entries: "ls (fs_tools.rs:294) — a count; the listing itself is the content text",
  extractor: "fetch_content (web/tools.rs:304-311) — provenance, dumped with the rest of the envelope",
  lines: "read (fs_tools.rs) — the line range the header shows comes from RAW INPUT offset/limit (readLineRange), not from details.lines",
  lines_read: "read (read_windows.rs window_details) — the returned line count the UI could derive from details.lines; dumped inside normalizeToolOutput's JSON dump, no TS reader names it",
  matches: "find/grep (search.rs:130,182,403) and get_search_content (web/tools.rs:408,421) — the matches are the content text; the count is dumped",
  moveOutcome: "move_task (agent/host_tools/exec.rs, the `moveOutcome` envelope) — the host tool's move answer {toStage,onEnter,note}; `onEnter` is opaque to its producer and the desktop's boost note rides the separate `moveTask` COMMAND return (store/tasks.ts's boostNotes), never a tool result, so this copy is dumped",
  next_offset: "read (read_windows.rs window_details) — the one-based next unread line for paging (null at EOF); the header's range comes from RAW INPUT, and no TS reader names the key, so it rides the JSON dump",
  occurrences: "edit (fs_tools.rs:183) — dumped; the editChangeStat chip is computed from RAW INPUT edits",
  offset: "read (read_windows.rs window_details) — the one-based window start echoed from RAW INPUT; the header reads offset/limit off rawInput (a different frame), so details.offset is dumped",
  operation: "manage_todo_list (interactive/mod.rs:227,243,310,349) — the header's `operation` comes from RAW INPUT; the Checklist reads the separate todos_update push",
  path: "read/write/edit/ls/read_skill (fs_tools.rs, skills.rs:196) — the header's `path` comes from RAW INPUT (summarizeToolCall/fileSummaries); details.path is dumped",
  reason: "sudo_exec (interactive/mod.rs sudo arms) — the modal already showed the reason at prompt time; the result's copy is dumped. NOTE the name collision: summarizeToolCall's `reason` reads the COMPACTION card's rawInput, a different frame",
  renderer: "fetch_content (web/tools.rs:315, optional) — dumped",
  rendererNote: "fetch_content (web/tools.rs:318, optional) — dumped",
  responseId: "web_search/fetch_content/get_search_content (web/tools.rs) — the handle the model passes BACK as an argument; the header reads it from RAW INPUT (response_id/responseId), never from details",
  resultCount: "web_search (web/tools.rs:183) — a count; the results are the content text",
  saved: "bash/find/grep (saved_outputs.rs save_or_receipt, merged by the executors) — whether the large output was saved to the session's tool-results directory; no TS reader names it, so it rides normalizeToolOutput's JSON dump",
  saved_bytes: "bash/find/grep (saved_outputs.rs save_or_receipt) — the byte count of the captured output that was saved; no TS reader names it, so it rides normalizeToolOutput's JSON dump",
  saved_path: "bash/find/grep (saved_outputs.rs save_or_receipt) — the path of the saved output file under the session's tool-results directory; the header's path comes from RAW INPUT, never from details.saved_path, so it is dumped",
  save_failed: "bash/find/grep (saved_outputs.rs save_or_receipt) — true when storage could not be created safely and the model got a bounded inline excerpt instead; no TS reader names it, so it rides normalizeToolOutput's JSON dump",
  scope: "read_skill (skills.rs:162) — provenance, dumped",
  search_truncated: "find/grep (saved_outputs.rs save_or_receipt) — true when the search output was already bounded by max_results / -m before saving; the saved file is never claimed to be a complete search result. No TS reader names it, so it rides normalizeToolOutput's JSON dump",
  sessionHistory: "get_session_history (agent/host_tools/exec/history.rs) — the actual transcript rows {sessionId,rows,hasMore,nextCursor,nextStart}; no TS reader names this envelope, so it rides normalizeToolOutput's JSON dump",
  sessionWorktree: "create_session_worktree (agent/host_tools/exec/worktree.rs) — the created/reused worktree result {sessionId,cwd,branch,created,outsideSpace}; no TS reader names this envelope, so it rides normalizeToolOutput's JSON dump",
  sessionWorktrees: "list_session_worktrees (agent/host_tools/exec/worktree.rs) — the actual entries {path,branch,detached}; no TS reader names this envelope, so it rides normalizeToolOutput's JSON dump",
  skill: "read_skill (skills.rs:162,196) — the header's skill name comes from RAW INPUT `name`",
  skills: "list_skills (skills.rs:54,65) — a count; the catalog is the content text",
  task: "get_task / create_task / edit_task (agent/host_tools/exec.rs — `get_task`'s `TaskDetail` arm and the `row_result` helper the two write verbs share) — the host tool's ROW payload on the details ENVELOPE, dumped. NOTE the frame collision this row exists to name: the reader union's `task` is read off a subagent `results[i]` / `progress[i]` ENTRY (the subagent's task description) — a nested frame, which the file's nesting rule charges to its CONTAINER, not to a key. Same spelling, different frame, different meaning, so this producer key is unread and NOT spanning; see `ENVELOPE_READER_FIELDS`",
  stderr: "sudo_exec (interactive/mod.rs sudo arms) — the failure text comes from details.error (failureText) or the content text, never from details.stderr",
  stdout: "sudo_exec (interactive/mod.rs sudo arms) — success puts the scrubbed stdout in content[0].text; the details copy is dumped",
  title: "fetch_content (web/tools.rs:304-311) — dumped (and NOT the tool-call `title`, which is the tool name: a different frame and a different meaning)",
  todos: "manage_todo_list (interactive/mod.rs:227,243,310,349) — the board renders the todos_update push (ChecklistPanel reads useInteractive.todos), not this copy",
  total_lines: "read (read_windows.rs window_details) — the file's total line count, null until EOF is known; no TS reader names it, so it rides normalizeToolOutput's JSON dump",
  truncated: "bash/find/grep/fetch_content (bash.rs:427, search.rs, web/tools.rs) — the truncation note is appended to the CONTENT text; the flag is dumped",
  url: "fetch_content (web/tools.rs:304-311) — the header's url comes from RAW INPUT; details.url is dumped",
  was_truncated: "read (read_windows.rs window_details) — whether a line/byte limit prevented EOF; no TS reader names it, so it rides the JSON dump",
  wordCount: "fetch_content (web/tools.rs:304-311) — dumped",
};

/** The spanning keys — LIVE producer keys the TS reader ALSO reads. Derived, not
 *  declared: the assertion below recomputes it so the annotation cannot drift from
 *  the measurement it claims to summarise.
 *
 *  The two `as const` tuples have DISJOINT literal element types (a producer key is
 *  not a reader field name by construction), so TS refuses a direct
 *  `tupleA.includes(tupleBElement)` — the membership test is widened to
 *  `readonly string[]` on purpose: the assertion that follows is what pins the
 *  result, not the element type. */
const asStringKeys = (values: readonly string[]): readonly string[] => values;
const SPANNING_KEYS = PRODUCER_KEYS.filter(
  (k) => asStringKeys(ENVELOPE_READER_FIELDS).includes(k),
).sort();

/** Look a reason up by an arbitrary string (the runtime assertion walks
 *  `Object.keys`, whose element type is `string`, while the table's key type is the
 *  derived `UnreadProducerKey`). `undefined` for a key the table does not carry,
 *  which the assertion reads as "no reason written" — the failure the test wants. */
const reasonFor = (key: string): string | undefined =>
  (UNREAD_BY_NAME_REASONS as Readonly<Record<string, string>>)[key];

describe("Part 1 — the frozen producer list (the contract task08 copies)", () => {
  it("PRODUCER_KEYS is non-empty and duplicate-free (vacuity guard 2)", () => {
    expect(PRODUCER_KEYS.length).toBeGreaterThan(0);
    expect(new Set(PRODUCER_KEYS).size).toBe(PRODUCER_KEYS.length);
  });

  it("PRODUCER_KEYS' as-const TYPE is exactly the frozen 54-name tuple (vacuity guard 3)", () => {
    // `FROZEN_TUPLE_PIN` is typed `true` only while the const's type matches the
    // frozen tuple — a deleted/added/reordered key or a collapse to `string[]`
    // fails `pnpm build` before this line ever runs. The runtime reads below pin the
    // LENGTH, so a list that shrank to something the tuple alias does not describe
    // cannot pass by being merely non-empty.
    expect(FROZEN_TUPLE_PIN).toBe(true);
    expect(PRODUCER_KEYS.length).toBe(54);
    expect([...PRODUCER_KEYS].sort()).toEqual([...PRODUCER_KEYS]);
  });
});

describe("Part 2 — the reader side, in two annotated columns", () => {
  it("the reader walk is NOT BLIND: it visited every named reader by name and every one contributed a read (vacuity guard 1)", () => {
    // The census pattern's own failure wording (`childproc.rs:754`): a walk that
    // found nothing would make EVERY assertion below vacuous, so this runs first
    // and says which reader went blind.
    expect(walk.length).toBe(READERS.length);
    const blind = walk
      .filter(
        (row) => row.envelope.length === 0 && row.resultFrame.length === 0 && row.inputFrame.length === 0,
      )
      .map((row) => `${row.reader} (${row.file})`);
    expect(blind).toEqual([]);
    expect(READER_ENVELOPE_KEYS.size).toBeGreaterThan(0);
    // The named readers are the plan's list, and the deleted one-line-activity
    // helper is NOT among them — it was removed as a third copy of a covered
    // behaviour, so the registry must not keep crediting it with reads.
    expect(walk.map((row) => row.reader)).toEqual([
      "summarizeToolCall",
      "normalizeToolOutput",
      "failureText",
      "subagentActivityLine",
      "summarizeSubagentDetails",
      "summarizeSubagentFor",
      "extractTargetInfo",
      "getActivityDisplay",
    ]);
  });

  it("every TS details-field read is a member of the one agreed reader union (live + legacy-envelope)", () => {
    // The direction that matters: a NEW `details.foo` read reddens this test before
    // CI sees it, and the fix is to add `foo` to the union WITH its column — never
    // to loosen this assertion.
    const undeclared = [...READER_ENVELOPE_KEYS]
      .filter((k) => !(READER_UNION_FIELDS as readonly string[]).includes(k))
      .sort();
    expect(undeclared).toEqual([]);
  });

  it("every field of the 25-field union is actually read (the union has no invented member)", () => {
    const unread = READER_UNION_FIELDS.filter(
      (k) => !READER_ENVELOPE_KEYS.has(k) && !CARD_READS.has(k),
    );
    expect(unread).toEqual([]);
    expect(READER_UNION_FIELDS.length).toBe(25);
    expect(new Set(READER_UNION_FIELDS).size).toBe(25);
  });

  it("Part 2a: every enumerated LIVE reader read is still a real read", () => {
    // The cards' reads count too (they are live readers — `SubagentDelegatingCard`
    // of `error`/`exitCode`/`status`/`results`, the `CodemodeCard` of `calls`), so
    // the pair set is the walk PLUS each card's key names. Both card read-sets
    // must be folded in here: a `LIVE_READER_READS` entry naming a card whose
    // read-set this builder ignores would fail, which is the point — the pair has
    // to be CONSTRUCTED, not merely written down.
    const cardPairs = (reader: string, reads: ReadonlySet<string>): string[] =>
      [...reads].map((key) => `${reader} → ${key}`);
    const found = new Set([
      ...walk.flatMap((row) => row.envelope.map((k) => `${row.reader} → ${k}`)),
      ...cardPairs("SubagentDelegatingCard", CARD_READS),
      ...cardPairs("CodemodeCard", CODEMODE_CARD_READS),
      ...cardPairs("searchProviderOf", TOOL_CALL_CARD_READS),
    ]);
    const missing = LIVE_READER_READS.filter((pair) => !found.has(pair));
    expect(missing).toEqual([]);
    expect(LIVE_READER_READS.length).toBeGreaterThan(0);
  });

  it("Part 2b: the legacy envelope is EXACTLY the reader fields no current producer emits", () => {
    const legacyKeys = LEGACY_ENVELOPE_FIELDS.map((f) => f.key);
    expect(new Set(legacyKeys).size).toBe(legacyKeys.length);

    // (a) no legacy member is a producer key — the split rule, in one line;
    const emitted = legacyKeys.filter((k) => (PRODUCER_KEYS as readonly string[]).includes(k));
    expect(emitted).toEqual([]);
    // (b) every legacy member IS read (otherwise it is not a reader field and does
    //     not belong in this list at all);
    const unread = legacyKeys.filter((k) => !READER_ENVELOPE_KEYS.has(k));
    expect(unread).toEqual([]);
    // (c) the list is COMPLETE, in three columns: every envelope key the walk found
    //     is either a LIVE producer key (Part 2c's spanning set), one of the 5
    //     container-level legacy members, or an entry field nested inside one of
    //     those containers. This is the direction that catches a new envelope read
    //     sneaking in unlabelled.
    const entryKeys = ENVELOPE_ENTRY_FIELDS.map((f) => f.key);
    const unannotated = [...READER_ENVELOPE_KEYS]
      .filter(
        (k) =>
          !(PRODUCER_KEYS as readonly string[]).includes(k) &&
          !(legacyKeys as readonly string[]).includes(k) &&
          !(entryKeys as readonly string[]).includes(k),
      )
      .sort();
    expect(unannotated).toEqual([]);
    // (d) every member carries its reason — the reason is part of the list, not a
    //     comment beside an anonymous allowance.
    const reasonless = LEGACY_ENVELOPE_FIELDS.filter((f) => f.why.trim().length < 20).map((f) => f.key);
    expect(reasonless).toEqual([]);
    const entryReasonless = ENVELOPE_ENTRY_FIELDS.filter(
      (f) => f.why.trim().length < 20 || f.container.trim() === "",
    ).map((f) => f.key);
    expect(entryReasonless).toEqual([]);
  });

  it("the three reader columns partition the 25-field union EXACTLY (no key in two columns, none in none)", () => {
    // The registry's shape, stated as a fact: a reader field is either a LIVE
    // producer key the reader also reads (spanning), a container-level legacy
    // envelope field, or a field nested inside one of those containers. Three
    // columns, disjoint, and their union is the whole 26 — which is what makes the
    // lists auditable instead of three overlapping prose lists.
    const legacyKeys = LEGACY_ENVELOPE_FIELDS.map((f) => f.key);
    const entryKeys = ENVELOPE_ENTRY_FIELDS.map((f) => f.key);
    const columns = [...SPANNING_KEYS, ...legacyKeys, ...entryKeys];

    // Disjoint: no key appears in two columns.
    expect(new Set(columns).size).toBe(columns.length);
    // Complete: the columns are exactly the declared union.
    expect([...columns].sort()).toEqual([...READER_UNION_FIELDS].sort());

    // An entry field's container must be one of the two envelope ARRAYS. `progress`
    // is a legacy container (no producer emits it at all); `results` is the
    // SPANNING one — web_search (web/tools.rs:183) and ask (harness/ask.rs:336-340)
    // do emit a `results` array, but of THEIR OWN payload, never a list of subagent
    // entries — so an entry read from `results` has no producer for the same
    // inherited reason. The container column is what stops a per-entry field being
    // argued away as "unread" when only its container is emitted elsewhere.
    const containers = ["progress", "results"];
    const badContainer = ENVELOPE_ENTRY_FIELDS.filter(
      (f) => !f.container.split(" + ").every((c) => containers.includes(c)),
    ).map((f) => f.key);
    expect(badContainer).toEqual([]);

    // `ENVELOPE_ENTRY_KEYS` is the LITERAL spelling the type-level
    // `UnreadProducerKey` derivation subtracts, and it exists only because
    // `ENVELOPE_ENTRY_FIELDS` is annotated `key: string` (a `string` subtraction
    // would widen that guard to `never`, i.e. a guard that can never fail). Two
    // spellings of one list is a drift risk this line closes: the literal must be
    // exactly the annotated table's keys, so the type-level half and the runtime
    // half subtract the SAME set.
    expect([...ENVELOPE_ENTRY_KEYS].sort()).toEqual(
      ENVELOPE_ENTRY_FIELDS.map((f) => f.key).sort(),
    );
    // And the envelope-level reader list is the union minus exactly those — the
    // statement `task` is not spanning rests on it, so it is measured and not
    // asserted by prose.
    expect([...ENVELOPE_READER_FIELDS].sort()).toEqual(
      READER_UNION_FIELDS.filter((f) => !ENVELOPE_ENTRY_KEYS.includes(f as never)).slice().sort(),
    );
    expect(ENVELOPE_READER_FIELDS).not.toContain("task");
    expect(READER_UNION_FIELDS).toContain("task");
  });

  it("Part 2c: every producer key is either a live reader field or an explicitly-annotated wire-for-UI key", () => {
    // The exception list's CONTENTS are computed, never hand-enumerated: whatever
    // this set difference yields IS the list, and the hand-written part is the
    // per-key reason. A producer key that gains a reader drops out of the
    // difference and then fails the "every key has a reason" check below until the
    // table is updated — the table cannot quietly outlive its subject.
    const liveReaderKeys = new Set<string>(LIVE_READER_READS.map((p) => p.split(" → ")[1]));
    const exceptions = PRODUCER_KEYS.filter((k) => !liveReaderKeys.has(k)).sort();

    const annotated = Object.keys(UNREAD_BY_NAME_REASONS).sort();
    expect(exceptions).toEqual(annotated);

    // The six spanning keys (`calls`, `error`, `exitCode`, `provider`, `results`,
    // `status`) are live producer keys the reader ALSO reads, so they must NOT be
    // in the exception list — that is the whole difference between this table and a
    // naive "TS-only-by-name" bucket. The literal is in the derive's SORTED order
    // (`SPANNING_KEYS` ends in `.sort()`), not append-last.
    expect(SPANNING_KEYS).toEqual([
      "calls",
      "error",
      "exitCode",
      "provider",
      "results",
      "status",
    ]);
    for (const key of SPANNING_KEYS) expect(annotated).not.toContain(key);

    const reasonless = annotated.filter((k) => (reasonFor(k) ?? "").trim().length < 20);
    expect(reasonless).toEqual([]);

    // The exception set and the legacy envelope are DISJOINT by construction (one
    // is producer-side-unread, the other reader-side-unproduced) and together they
    // account for every disagreement between the two vocabularies.
    const legacyKeys = LEGACY_ENVELOPE_FIELDS.map((f) => f.key);
    expect(annotated.filter((k) => legacyKeys.includes(k))).toEqual([]);

    // The cross-half agreement holds BY CONSTRUCTION of the two lists: they are the
    // deliverable, and every file load reruns these assertions, so an edit to
    // either half drifts the registry here — before CI, before review, before the
    // wire can carry the change.
  });

  it("the reader walk reports its readings (the census is auditable, not just non-empty)", () => {
    // Not an equality assertion — a PRINTED measurement, so a future reader can see
    // what the guard actually collected instead of trusting that it collected
    // something. Kept as a test so `pnpm test` prints it on every run.
    const report = walk.map(
      (row) => `${row.reader}: [${row.envelope.join(", ")}]`,
    );
    console.info("[toolDetailsRegistry] details-frame reads:\n  " + report.join("\n  "));
    console.info("[toolDetailsRegistry] card envelope reads: [" + [...CARD_READS].sort().join(", ") + "]");
    console.info("[toolDetailsRegistry] codemode card reads: [" + [...CODEMODE_CARD_READS].sort().join(", ") + "]");
    console.info("[toolDetailsRegistry] search-provider reader reads: [" + [...TOOL_CALL_CARD_READS].sort().join(", ") + "]");
    expect(report.length).toBe(READERS.length);
  });
});

// ─────────────────────────────────────────────────────────────────────────────
// PART 3 — THE SHAPE FIXTURES (this task's TS-side half of the round-trip pin)
// ─────────────────────────────────────────────────────────────────────────────
//
// Task08 owns the exact Rust round-trip (`tool_result_response_value`, the one
// production Rust reader). This table is the TS-side shape register: ONE fixture
// per shape group in the plan's producer register, each written tree-FIRST against
// what the current emitters build, each asserting it survives the reader treatment
// the real readers give it — `normalizeToolOutput`'s `details` dump and
// `extractTargetInfo`'s `Record<string, unknown>` hand-off — UNCHANGED. A key a
// reader coerced, renamed or dropped fails here, at the same seam the Part-1 list
// and the Part-2c exception table are read from.
//
// The `payload` values are the shapes the Rust side actually serialises (read off
// the tree at this HEAD, not invented): the engine's `TodoItem` is `{content, status}` with
// `description` OMITTED when absent (`todo.rs:38-43`, `skip_serializing_if`), a
// web-search item is `{title, url, snippet}` with `publishedDate` omitted
// (`web/providers/types.rs:8-14`), an `ask` result is `{id, question, options,
// multi, selected}` with `description`/`custom` omitted (`harness/ask.rs:244-254`),
// and `SkillScope` serialises lowercase (`skills.rs:82-96`).

type DetailsFixture = {
  /** The shape group's name, quoted in the assertion messages. */
  readonly group: string;
  /** The Rust emitter(s) this group stands for — the anchor for the shape. */
  readonly emittedBy: readonly string[];
  /** The exact key set the register lists for those sites (checked, not prose). */
  readonly registerKeys: readonly string[];
  readonly payload: Record<string, unknown>;
};

const DETAILS_FIXTURES: readonly DetailsFixture[] = [
  {
    // The single-key failure envelope. Every error arm in the register emits
    // exactly this shape and nothing else.
    group: "{error} — the failure envelope",
    emittedBy: [
      "web/tools.rs:94,194,209,232,257,328,347 (the seven web error arms)",
      "interactive/mod.rs:243,310 (the todo write error arms, alongside operation/todos)",
    ],
    registerKeys: ["error"],
    payload: { error: "web_search: the search provider returned no results" },
  },
  {
    group: "{operation, todos} — manage_todo_list read",
    emittedBy: ["interactive/mod.rs:227"],
    registerKeys: ["operation", "todos"],
    payload: {
      operation: "read",
      todos: [{ content: "Pin the details vocabulary", status: "pending" }],
    },
  },
  {
    group: "{operation, todos, error} — manage_todo_list write rejection",
    emittedBy: ["interactive/mod.rs:243 (todoList required), interactive/mod.rs:310 (validate errors)"],
    registerKeys: ["operation", "todos", "error"],
    payload: {
      operation: "write",
      todos: [{ content: "Pin the details vocabulary", status: "pending" }],
      error: "Item 1: status must be one of pending, in_progress, completed",
    },
  },
  {
    group: "{operation, todos} — manage_todo_list write accepted (the stored list)",
    emittedBy: ["interactive/mod.rs:349"],
    registerKeys: ["operation", "todos"],
    payload: {
      operation: "write",
      todos: [
        { content: "Pin the details vocabulary", status: "in_progress" },
        { content: "Delete the dead fields", status: "pending", description: "RawResultItem.usage" },
      ],
    },
  },
  {
    group: "{command, reason, exitCode, stdout, stderr, error} — sudo_exec error arm",
    emittedBy: [
      "interactive/mod.rs:400,466,539 (pre-flight: exitCode null, empty stdout/stderr)",
      "interactive/mod.rs:600,619,647 (post-run: the observed exitCode + a classifier note)",
    ],
    registerKeys: ["command", "reason", "exitCode", "stdout", "stderr", "error"],
    payload: {
      command: "apt update",
      reason: "the package index has to be refreshed before the install",
      exitCode: null,
      stdout: "",
      stderr: "",
      error: "command not confirmed",
    },
  },
  {
    group: "{command, reason, exitCode, stdout, stderr} — sudo_exec success arm (no error key at all)",
    emittedBy: ["interactive/mod.rs:674"],
    registerKeys: ["command", "reason", "exitCode", "stdout", "stderr"],
    payload: {
      command: "apt update",
      reason: "the package index has to be refreshed before the install",
      exitCode: 0,
      stdout: "Reading package lists...\n",
      stderr: "",
    },
  },
  {
    group: "{exitCode, truncated, cancelled} — bash",
    emittedBy: ["exec/bash.rs:427"],
    registerKeys: ["exitCode", "truncated", "cancelled"],
    payload: { exitCode: 0, truncated: false, cancelled: false },
  },
  {
    // The bash saved-output receipt shape: the receipt keys
    // `saved`, `saved_path`, `saved_bytes`, `capture_truncated` join the
    // existing bash envelope. `save_failed` appears instead of a real
    // `saved_path` when the save could not complete.
    group: "{exitCode, truncated, cancelled, saved, saved_path, saved_bytes, capture_truncated} — bash saved-output receipt",
    emittedBy: ["exec/saved_outputs.rs save_or_receipt, merged by exec_bash"],
    registerKeys: [
      "exitCode", "truncated", "cancelled", "saved", "saved_path",
      "saved_bytes", "capture_truncated",
    ],
    payload: {
      exitCode: 0,
      truncated: false,
      cancelled: false,
      saved: true,
      saved_path: "/tmp/tool-results/s1/output-123-0.txt",
      saved_bytes: 40000,
      capture_truncated: false,
    },
  },
  {
    group: "{exitCode, truncated, cancelled, saved, saved_path, saved_bytes, capture_truncated, save_failed} — bash saved-output receipt (save failed)",
    emittedBy: ["exec/saved_outputs.rs save_or_receipt fallback, merged by exec_bash"],
    registerKeys: [
      "exitCode", "truncated", "cancelled", "saved", "saved_path",
      "saved_bytes", "capture_truncated", "save_failed",
    ],
    payload: {
      exitCode: 0,
      truncated: true,
      cancelled: false,
      saved: false,
      saved_path: null,
      saved_bytes: 102400,
      capture_truncated: true,
      save_failed: true,
    },
  },
  {
    group: "{path, lines} — read (the binary image read at lines 0)",
    emittedBy: ["exec/fs_tools.rs (binary image arm)"],
    registerKeys: ["path", "lines"],
    payload: { path: "src/assets/pixel.png", lines: 0 },
  },
  {
    // The text arm carries the continuation metadata the context-controls
    // Task 3 read contract adds: `offset`, `lines_read`, `total_lines`
    // (null until EOF is known), `next_offset` (one-based next unread line,
    // null at EOF), and `was_truncated`. `lines` keeps its existing meaning
    // — the number of RETURNED lines — alongside `lines_read`, which is the
    // same count under the explicit continuation name.
    group: "{path, lines, offset, lines_read, total_lines, next_offset, was_truncated} — read (text window)",
    emittedBy: ["exec/fs_tools.rs → read_windows.rs window_details (text arm)"],
    registerKeys: [
      "path", "lines", "offset", "lines_read", "total_lines", "next_offset",
      "was_truncated",
    ],
    payload: {
      path: "src/lib/toolOutput.ts",
      lines: 723,
      offset: 1,
      lines_read: 723,
      total_lines: 723,
      next_offset: null,
      was_truncated: false,
    },
  },
  {
    group: "{path, bytes} — write",
    emittedBy: ["exec/fs_tools.rs:121"],
    registerKeys: ["path", "bytes"],
    payload: { path: "notes/registry.md", bytes: 2048 },
  },
  {
    group: "{path, occurrences, diff} — edit",
    emittedBy: ["exec/fs_tools.rs:183"],
    registerKeys: ["path", "occurrences", "diff"],
    payload: {
      path: "notes/registry.md",
      occurrences: 1,
      diff: "--- a/notes/registry.md\n+++ b/notes/registry.md\n@@ -1 +1 @@\n-old\n+new\n",
    },
  },
  {
    group: "{entries} — ls (a COUNT, not the listing)",
    emittedBy: ["exec/fs_tools.rs:294"],
    registerKeys: ["entries"],
    payload: { entries: 12 },
  },
  {
    group: "{matches, truncated} — find / grep",
    emittedBy: ["exec/search.rs:130,182 (find), exec/search.rs:403 (grep)"],
    registerKeys: ["matches", "truncated"],
    payload: { matches: 3, truncated: true },
  },
  {
    // The find / grep saved-output receipt shape: the receipt keys join the
    // existing search envelope, and `search_truncated` marks output already
    // bounded by max_results / -m before saving.
    group: "{matches, truncated, saved, saved_path, saved_bytes, capture_truncated, search_truncated} — find / grep saved-output receipt",
    emittedBy: ["exec/saved_outputs.rs save_or_receipt, merged by exec_find / exec_grep"],
    registerKeys: [
      "matches", "truncated", "saved", "saved_path", "saved_bytes",
      "capture_truncated", "search_truncated",
    ],
    payload: {
      matches: 600,
      truncated: true,
      saved: true,
      saved_path: "/tmp/tool-results/s1/output-123-1.txt",
      saved_bytes: 12000,
      capture_truncated: false,
      search_truncated: true,
    },
  },
  {
    group: "{skills} — list_skills (a COUNT)",
    emittedBy: ["exec/skills.rs:54 (the empty catalog), exec/skills.rs:65"],
    registerKeys: ["skills"],
    payload: { skills: 7 },
  },
  {
    group: "{skill, scope, dir} — read_skill of a skill's own SKILL.md body",
    emittedBy: ["exec/skills.rs:162"],
    registerKeys: ["skill", "scope", "dir"],
    payload: { skill: "test-driven-development", scope: "user", dir: "/home/dev/.agents/skills/tdd" },
  },
  {
    group: "{skill, path} — read_skill of a file bundled with a skill",
    emittedBy: ["exec/skills.rs:196"],
    registerKeys: ["skill", "path"],
    payload: { skill: "test-driven-development", path: "references/red-green.md" },
  },
  {
    // TWO producers now stand behind this shape, and the provenance register says so.
    // `specstream_search_inner` (`agent/host_tools/exec/search.rs`, the arm that
    // inserts `provider` and `resultCount` into `to_details("results", …)`) emits the
    // SAME frame with ONE key missing — EXACTLY `provider`, `resultCount`, `results`,
    // and NO `responseId`, because this process cannot back a cache handle a later
    // `get_search_content` could resolve. It is deliberately FOLDED INTO this group
    // rather than given its own: its keys are a subset of a group already pinned here,
    // so a second group adds no fixture-side coverage (the guards below compare a
    // fixture's key set to its own `registerKeys` and require every `PRODUCER_KEYS`
    // key to appear in ≥1 group — both are already satisfied), while a near-identical
    // twin would double the drift surface for a frame no reader treats differently.
    // The new producer's exact key set is pinned Rust-side by the
    // `vec!["provider", "resultCount", "results"]` assertion in
    // `agent/host_tools/tests/search.rs`.
    group: "{responseId, provider, resultCount, results} — web_search",
    emittedBy: [
      "web/tools.rs — `exec_web_search` (the `Ok(outcome)` arm's `details`)",
      "agent/host_tools/exec/search.rs — `specstream_search_inner` (the three-key subset: `provider`, `resultCount`, `results`)",
    ],
    registerKeys: ["responseId", "provider", "resultCount", "results"],
    payload: {
      responseId: "resp_01",
      provider: "duckduckgo",
      resultCount: 1,
      results: [
        {
          title: "Type registries",
          url: "https://example.dev/registry",
          snippet: "A registry is a list you can diff.",
        },
      ],
    },
  },
  {
    group: "{responseId, url, title, wordCount, status, extractor, truncated} — fetch_content (renderer/rendererNote are OPTIONAL keys, inserted only when a renderer ran)",
    emittedBy: ["web/tools.rs:304-312 (the base object)"],
    registerKeys: ["responseId", "url", "title", "wordCount", "status", "extractor", "truncated"],
    payload: {
      responseId: "resp_02",
      url: "https://example.dev/registry",
      title: "Type registries",
      wordCount: 812,
      status: 200,
      extractor: "readability",
      truncated: false,
    },
  },
  {
    group: "{responseId, …, renderer, rendererNote} — fetch_content through the fallback renderer",
    emittedBy: ["web/tools.rs:314-319 (the two conditional inserts)"],
    registerKeys: [
      "responseId", "url", "title", "wordCount", "status", "extractor", "truncated",
      "renderer", "rendererNote",
    ],
    payload: {
      responseId: "resp_03",
      url: "https://example.dev/sheet",
      title: "A rendered table",
      wordCount: 96,
      status: 200,
      extractor: "raw",
      truncated: true,
      renderer: "browser",
      rendererNote: "the readability pass found no article body",
    },
  },
  {
    group: "{responseId, matches} — get_search_content with matches (the no-match arm sends matches: [])",
    emittedBy: ["web/tools.rs:408 (matches: []), web/tools.rs:421 (matches: [...])"],
    registerKeys: ["responseId", "matches"],
    payload: {
      responseId: "resp_02",
      matches: ["12:the registry is a list you can diff"],
    },
  },
  {
    group: "{calls} — codemode (the nested-call list on the PARENT ToolResult)",
    emittedBy: ["codemode (C2) — harness/loop/codemode.rs"],
    registerKeys: ["calls"],
    payload: {
      calls: [
        {
          toolCallId: "call_ab12/c0",
          toolName: "read",
          args: { path: "a.ts" },
          status: "ok",
          text: "line one",
          isError: false,
          details: {},
        },
      ],
    },
  },
  {
    group: "{responseId} — get_search_content's plain content slice",
    emittedBy: ["web/tools.rs:449"],
    registerKeys: ["responseId"],
    payload: { responseId: "resp_02" },
  },
  {
    group: "{results, customInput, description} — ask (the two keys the pre-plan list MISSED, and the spanning `results` key)",
    emittedBy: ["harness/ask.rs:336-340 → :346, :354"],
    registerKeys: ["results", "customInput", "description"],
    payload: {
      results: [
        {
          id: "q1",
          question: "Which list does task08 copy?",
          options: ["The frozen 34", "A re-derivation"],
          multi: false,
          selected: ["The frozen 34"],
        },
      ],
      customInput: null,
      description: null,
    },
  },
  // ── The D2 task seam (issue #180) ──────────────────────────────────────────
  //
  // Four keys the seven task tools add, shaped off the MERGED crate's DTOs (each
  // `#[serde(rename_all = "camelCase")]`), not off the plan's prose. `get_artifact`
  // is deliberately absent: it emits NO `details` on either arm, because the
  // markdown would then exist twice in one result (`exec.rs`'s own comment
  // at :407) — so there is no group to register for it, and inventing one would be
  // the ghost key the vacuity guards exist to catch.
  {
    group: "{board} — list_board (the row payload, keys-only artifacts)",
    emittedBy: [
      "agent/host_tools/exec.rs — `list_board`'s empty-board arm (`details` still rides)",
      "agent/host_tools/exec.rs — `list_board`'s populated arm",
    ],
    registerKeys: ["board"],
    payload: {
      board: [
        {
          id: "tsk_1a2b",
          spacePath: "/w/alpha",
          number: 3,
          title: "Wire up the board",
          body: "Cards need a detail modal.",
          specPath: null,
          stageSlug: "doing",
          sortOrder: 0,
          createdAt: 1,
          updatedAt: 2,
          artifactKeys: ["research", "spec"],
          // ADR 0124: `archived` is DERIVED in the Rust read (`stage_slug = 'archive'`),
          // so it is a real column-backed key on every row and serde always emits it.
          // `false` is the honest value for a `doing` card. The key order matches
          // `shape.rs`'s `expected(&[…])` list, which is the wire's serialisation order.
          archived: false,
          // `archived` rides in BOTH arms and so does `tags`: every arm that answers with
          // a card says the same thing about tags — comma-joined in insertion order, `""`
          // HERE for a card that carries none, never `null` (`TaskRow::tags` is a plain
          // `String`, the join of a nullable cell), `BoardRow` re-stating it at its literal
          // because the storage row never crosses the host boundary whole. `shape.rs` now
          // pins the read set at THIRTEEN keys against the write arm's TWELVE, `artifactKeys`
          // being the only difference between them.
          tags: "",
        },
      ],
    },
  },
  {
    group: "{task} — get_task / create_task / edit_task (the row payload)",
    emittedBy: [
      "agent/host_tools/exec.rs — `get_task`'s Some arm (the TaskDetail shape, with artifactKeys)",
      "agent/host_tools/exec.rs — `row_result`, shared by `create_task` and `edit_task` (the TaskRow shape, WITHOUT artifactKeys)",
    ],
    registerKeys: ["task"],
    payload: {
      // The `get_task` shape, because it is the wider of the two: the write verbs' `TaskRow`
      // is this SAME DTO minus `artifactKeys` ALONE — a write touched no artifact, so its
      // answer says nothing about them, because `row_result` serialises the storage row
      // directly and the storage row has no such column. `tags` is NOT part of that
      // difference any more: the write arm carried it for free through that direct
      // serialisation, the two read DTOs did not name it at their mapping literals until
      // 8c092b85 re-stated it in `exec/board.rs`, and a model could then tag a card through
      // `tag_task` and read no tags back. All three arms carry it now, and `artifactKeys` is
      // the only key the wider arm has that the narrower lacks. A `null` would be the wrong
      // fixture — `artifactKeys` is `Vec<String>`, so an artifact-less card is `[]`.
      task: {
        id: "tsk_1a2b",
        spacePath: "/w/alpha",
        number: 3,
        title: "Wire up the board",
        body: null,
        specPath: "docs/roadmap/x.md",
        stageSlug: "doing",
        sortOrder: 0,
        createdAt: 1,
        updatedAt: 2,
        artifactKeys: [],
        // The twelfth key, same as the `board` row above and for the same reason (ADR 0124:
        // derived from `stage_slug`, always emitted). The narrower arm the comment above
        // names — the write verbs' `TaskRow` — is this SAME list MINUS `artifactKeys` ALONE,
        // so `archived` and `tags` BOTH ride both arms and the two differ by one key and no
        // other; `shape.rs` pins the wider set at THIRTEEN keys, the narrower at TWELVE, and
        // asserts the gap between the counts is exactly one.
        archived: false,
        // The thirteenth and last key, the same field and value as the board row above: every
        // arm that answers with a card says the same thing about tags — comma-joined in
        // insertion order, `""` for a card that carries none, never `null`, because
        // `TaskRow::tags` is a plain `String` and the storage layer publishes `parse_tags`'
        // join of the nullable cell. `TaskDetail` re-states it at its own literal in
        // `exec/board.rs` rather than inheriting it, so a fixture without this key is one key
        // short of what `get_task` answers on the wire.
        tags: "",
      },
    },
  },
  {
    group: "{moveOutcome} — move_task (the opaque onEnter, all three arms present)",
    emittedBy: ["agent/host_tools/exec.rs — `move_task` (the `MoveToolOutcome` mapping, where the lossy-twin rule is enforced)"],
    registerKeys: ["moveOutcome"],
    payload: {
      // `onEnter` is OPAQUE to the crate (the boost it names needs the desktop's
      // `SessionManager`), and `note` is optional — the crate's `MoveOutcome`
      // serialises an absent note as `null`, so the fixture spells both keys.
      moveOutcome: { toStage: "doing", onEnter: "compact", note: "reordered to the end" },
    },
  },
  {
    group: "{artifactMeta} — write_artifact (meta only, never the markdown back)",
    emittedBy: ["agent/host_tools/exec.rs — `write_artifact` (meta only, never the markdown back)"],
    registerKeys: ["artifactMeta"],
    payload: {
      // `bytes` here is NESTED inside `artifactMeta` and counts against that whole
      // key, never as the top-level `bytes` the fs `write` arm emits — the same
      // nesting rule that charges `usage.input` to `usage`.
      artifactMeta: { key: "spec", updatedAt: 1700000000000, bytes: 2048 },
    },
  },
  {
    group: "{advanceAdvice} — mark_done (the launch instruction, the advancing arm)",
    emittedBy: [
      "agent/host_tools/exec/session.rs — `mark_done` (the `to_details(\"advanceAdvice\", &advice)` arm; the payload is `storage::AdvanceAdvice` serialised verbatim by `src-tauri/src/storage/db/advise.rs`'s single decider)",
    ],
    registerKeys: ["advanceAdvice"],
    payload: {
      // THE ADVANCING ARM, because it is the WIDER of the two: `advance: true`
      // carries a whole destination row, and every other arm is this same TEN keys
      // with `destination: null` — serde emits the key either way, so the key SET is
      // arm-invariant and one fixture pins it. `stop` is likewise PRESENT and `null`
      // here; unlike `AdvanceVerdict`, a `null` stop does NOT mean `advance` (the
      // Session-shaped refusals have no `ChainStop` spelling), which is exactly why
      // this payload carries a `reason` the caller branches on instead.
      //
      // The nested `destination` is a whole `StageRow` — all TWELVE keys the
      // `StageDto` mirror declares — and that is load-bearing, not decoration: ADR
      // 0098's rule is that the Skill a launch loads, the label a sentence names and
      // the prompt it prepends all come from the ONE row, so a launch works with no
      // board slice mounted. `nextOutcomes` is `null` (no edge carries a label, so
      // selection takes the head of `nextSlugs`), and `promptPrefix` is `null` (the
      // ONLY spelling of "no extra prompt" — `Some("")` is a value a person typed).
      //
      // The Rust half of this agreement is pinned by
      // `agent::host_tools::tests::shape::every_details_payload_key_set_matches_the_frozen_frontend_fixtures`,
      // which asserts the live payload's EXACT key set against these ten names.
      //
      // `startsNothing` is the tenth and it is the key the frontend's own guard is
      // written against: `advanceAdvice.ts`'s `isAdvanceAdvice` refuses a payload that
      // lacks it, precisely because `destinationOf` computes `launches:
      // !advice.startsNothing` and `!undefined` is `true` — a payload that lost the
      // field would launch a Session inside the Archive. `false` is the ordinary value
      // and the honest one here: `doing` is an ordinary column and an ordinary column
      // starts work when a card lands in it. `shape.rs` asserts the same `false`
      // against the live payload. The `true` arm is a destination in the Archive, which
      // is `mapping.rs`'s pin.
      advanceAdvice: {
        advance: true,
        stop: null,
        destination: {
          spacePath: "/w/alpha",
          slug: "doing",
          label: "Doing",
          sortOrder: 1,
          onEnter: "fresh",
          onEnterSkill: "research",
          nextSlugs: ["review", "done"],
          auto: true,
          promptPrefix: null,
          positionX: null,
          positionY: null,
          nextOutcomes: null,
        },
        reason: "advanced",
        maxSteps: 20,
        ceilingUsd: 10,
        taskId: "tsk_1a2b",
        spacePath: "/w/alpha",
        alreadyLaunched: false,
        startsNothing: false,
      },
    },
  },
  {
    group: "{sessionHistory} — get_session_history (actual transcript rows)",
    emittedBy: ["agent/host_tools/exec/history.rs — get_session_history"],
    registerKeys: ["sessionHistory"],
    payload: {
      sessionHistory: {
        sessionId: "s2",
        rows: [
          {
            id: 1,
            sessionId: "s2",
            kind: "user",
            messageKey: null,
            payload: "{\"text\":\"hello\"}",
            createdAt: 1000,
          },
        ],
        hasMore: false,
        nextCursor: null,
        nextStart: null,
      },
    },
  },
  {
    group: "{sessionWorktree} — create_session_worktree (actual result fields)",
    emittedBy: ["agent/host_tools/exec/worktree.rs — create_session_worktree"],
    registerKeys: ["sessionWorktree"],
    payload: {
      sessionWorktree: {
        sessionId: "s1",
        cwd: "/tmp/worktrees/one",
        branch: "feature/one",
        created: true,
        outsideSpace: true,
      },
    },
  },
  {
    group: "{sessionWorktrees} — list_session_worktrees (actual entries)",
    emittedBy: ["agent/host_tools/exec/worktree.rs — list_session_worktrees"],
    registerKeys: ["sessionWorktrees"],
    payload: {
      sessionWorktrees: [
        { path: "/tmp/worktrees/one", branch: "feature/one", detached: false },
        { path: "/tmp/worktrees/detached", branch: null, detached: true },
      ],
    },
  },
];

/** The keys one fixture carries, as the strings the coverage guard reads. */
const fixtureKeys = (fixture: DetailsFixture): string[] => Object.keys(fixture.payload);

describe("Part 3 — the details shape fixtures round-trip unchanged through the TS readers", () => {
  it.each(DETAILS_FIXTURES.map((f) => [f.group, f] as const))(
    "%s survives the Record<string, unknown> reader treatment unchanged",
    (_group, fixture) => {
      // Guard FIRST: a fixture is only evidence if it carries the keys its own
      // register row claims, and if the readers really accept it.
      expect(fixtureKeys(fixture).slice().sort()).toEqual(
        [...fixture.registerKeys].sort(),
      );
      expect(Object.keys(fixture.payload).length).toBeGreaterThan(0);

      // The JSON leg — the wire itself. `tool_result_response_value` (task08's pin)
      // serialises `details` verbatim, and the TS display path is `JSON.stringify`,
      // so a key the JS side cannot represent (a `Date`, a `Map`, an `undefined`
      // that would coerce away) shows up HERE.
      expect(JSON.parse(JSON.stringify(fixture.payload))).toEqual(fixture.payload);

      // The `extractTargetInfo` leg — the card's `details` hand-off. The card takes
      // `details` as a `Record<string, unknown>` and passes it to the row builder
      // untouched; the reader must neither lose a key nor invent one.
      expect(extractTargetInfo(undefined, { details: fixture.payload }).details).toEqual(
        fixture.payload,
      );

      // The `normalizeToolOutput` leg — the display dump for a result whose text
      // items are empty (the arm that actually consults `details`).
      expect(normalizeToolOutput({ content: [], details: fixture.payload })).toBe(
        JSON.stringify(fixture.payload),
      );
    },
  );

  it("no fixture carries a key outside the frozen producer list (the fixture→list direction of the cross-pin)", () => {
    const outside = DETAILS_FIXTURES.flatMap((f) =>
      fixtureKeys(f)
        .filter((k) => !(PRODUCER_KEYS as readonly string[]).includes(k))
        .map((k) => `${f.group} → ${k}`),
    );
    expect(outside).toEqual([]);
  });

  it("every PRODUCER_KEYS key appears in ≥1 Part-3 fixture group (vacuity guard 4: the list and the fixtures are one agreement)", () => {
    // The mirror of the check above, and the fixture-side answer to the vet's
    // vacuity concern: the Part-1 list and the Part-3 table are two copies of the
    // same agreement. A producer key added to the list without a fixture — or a
    // fixture group that dropped a key — reddens HERE.
    const covered = new Set(DETAILS_FIXTURES.flatMap(fixtureKeys));
    const uncovered = PRODUCER_KEYS.filter((k) => !covered.has(k));
    expect(uncovered).toEqual([]);
    expect(covered.size).toBeGreaterThan(0);
    // And the coverage is not one mega-fixture: one group per shape in the plan's
    // register, so a shape (not just a key) that disappears is noticed.
    expect(DETAILS_FIXTURES.length).toBeGreaterThan(10);
  });
});
