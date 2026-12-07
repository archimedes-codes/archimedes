/**
 * The **Task launch prompt** — the one place a Task's context is turned into the
 * first USER message of a Session, shared by every surface that opens a Session
 * *for* a card (the card's primary-next-step pill, one button per outgoing edge on
 * the Task detail modal, and the New Task modal's destination buttons).
 *
 * WHY THIS MOVED OUT OF `NewTaskDialog.tsx`. That file owned `escapeAttr` and
 * `taskBlock` privately, and it owned them correctly (the reasoning below is
 * largely its own, carried over verbatim). Task interaction adds a SECOND family
 * of launch surfaces — a card's launch buttons start a Session against an
 * ALREADY-EXISTING card — and a second copy of a prompt-injection boundary is
 * exactly the drift this repo keeps documenting: the escape rules would be spelled
 * twice and only one of them would get fixed. So the block builder lives here, in
 * `lib/` (pure, no store — `layerBoundary.test.ts` forbids the upward edge), and
 * every surface imports it.
 *
 * ## The destination Stage is the input, not a mode (issue #179, ADR 0098)
 *
 * This module used to own a mode table — `TASK_LAUNCH_MODES` plus
 * `skillOfMode` / `stageOfMode` / `instructionOfMode` — that decided which Skill a
 * launch loaded and which column it filed into. That table was a SECOND authority
 * beside the `stages` rows, and it was already losing: `stageOfMode("research")`
 * returned the literal `"research"` for a column a Space is free to rename, and
 * `store/taskLaunch.ts` printed "This Space has no `research` column" as the sound
 * of that disagreement. ADR 0098 made the **Stage** row the sole authority, so the
 * table is DELETED rather than kept as a fallback, and what arrives here instead is
 * one [`TaskLaunchDestination`] the caller resolved from the board it is rendering.
 *
 * ## The context is a USER message and never a system seed
 *
 * `StartEnv.system_prompt` exists and the desktop passes `None` for every main
 * Session, so a seed looks free. It is not: the harness's `(Fresh, Some(seed))`
 * start arm calls `prepend_system` and never `build_main_prompt`, so a "seeded"
 * Task Session opens blind to its own `<tools>` section, its discovered skills,
 * its `cwd` and `AGENTS.md`. `startTaskSession` therefore takes NO context
 * argument at all, and the task arrives as the first user message — the shape
 * `expandMentions` already uses for `<skill>` / `<agent>` / `<mcp>` blocks
 * (ADR 0013: expanded on send, BEFORE the message is recorded, so the bubble, the
 * persisted row and the wire text are ONE string).
 *
 * ## The order of the parts is the contract
 *
 * The column's extra prompt FIRST (when it has one), the destination's `$skill` token
 * ahead of the block, `<task>` block LAST:
 *  - the token sits where the instruction sits, so `expandMentions` — which APPENDS
 *    its block at the END of the text it is given — puts any expanded block ahead of
 *    the task block rather than after it;
 *  - the task block is appended AFTER expansion, never before. A Task title is free
 *    text and a title containing `$some-skill` would otherwise be expanded into a
 *    skill block by a card a harness tool created. `NewTaskDialog.test.tsx`'s case
 *    *"Research loads the research skill and appends the task block"* pins the
 *    `$research`-before-`<task ` ordering for the create surface and this module is
 *    what makes it true for every surface.
 *
 * Note what is NOT pinned any more: PR #178 deleted the older assertion that
 * compared `indexOf("<skill")` to `indexOf("<task ")`, because that shape described
 * an INLINED skill and inlining is what was removed — it put 18 KB of SKILL.md into
 * the user's own bubble. A model-visible Skill ships the bare token (spec §6.2), so
 * the live pin is about the token. Do not re-create the deleted assertion.
 */
import type { TaskRow } from "./tauri";

/**
 * The **destination Stage** a launch is aimed at — the whole of what a launch needs
 * to know about a column, and every field of it is DATA read from a `StageDto`.
 *
 * This shape is the replacement for the deleted mode union: where a mode was a
 * TypeScript literal that a `switch` translated into a skill name and a column, a
 * destination IS the row. The caller (`store/taskLaunch`, from the same
 * `boardsBySpace` slice the board renders) resolves it, so a Space that renames or
 * reorders its columns changes the prompt, the gate and the move together, with no
 * code to edit.
 *
 * `slug` and `onEnterSkill` are the two wire fields (`stages.slug`,
 * `stages.on_enter_skill`); `label` is `stages.label`, which is what the instruction
 * sentence is built from (spec §6.1 accepts the rough edge that a Stage labelled
 * `WIP` produces "Let's work on WIP." — data over prose, and a per-Stage prompt
 * field is the additive later fix).
 */
export interface TaskLaunchDestination {
  /** The Stage's slug — the column the card is written into by the move. */
  slug: string;
  /** The Stage's display label — the instruction sentence "Let's work on <label>." */
  label: string;
  /** The Stage's `on_enter_skill`, or `null` for a Stage that loads no Skill. */
  onEnterSkill: string | null;
  /** The Stage's **extra prompt** (`stages.prompt_prefix`) — the column-specific
   *  steering text that goes **before** this column's Skill launch, so a column can
   *  carry a Skill (`$research`) AND its own framing, and a chain of columns becomes
   *  Skill A → Skill B → Skill C each with its own.
   *
   *  REQUIRED and not optional, on `StageDto.auto`'s argument (T3): an optional field
   *  compiles against every fixture and then silently contributes nothing when a real
   *  `StageDto` arrives — which is precisely how `prompt_prefix` ended up a control
   *  that wrote into the void for a whole task. `null` means NO extra prompt and is
   *  what every pre-existing column holds (the column has no SQL `DEFAULT`), so the
   *  common value is the one that changes no byte of any message.
   *
   *  Expanding or not is decided by WHERE it lands, not by this field: it is part of
   *  the head and therefore passes through `expand` — see [`headOfLaunch`]'s doc for the
   *  author/card asymmetry that makes that right rather than an oversight. */
  promptPrefix: string | null;
  /** Does arriving here start a Session? `true` (absent = `true`) for every Stage a
   *  board can lead you to; `false` for exactly one thing, the New Task modal's
   *  save-only button ([`SAVE_ONLY`] in `store/taskLaunch`).
   *
   *  OPTIONAL and read by ONE consumer: `createTaskFromDraft`. This module never
   *  looks at it, because a message is only ever built for a launch — so a
   *  destination resolved from a `StageDto` has nothing to say about launching, and
   *  the three-key shape spec §6.1 describes (`{ slug, label, onEnterSkill }`) is the
   *  one thing this interface NO LONGER accepts: `promptPrefix` is REQUIRED, so a
   *  literal has to say whether its column has extra framing (see that field for why
   *  an optional one is the defect and not the fix). It
   *  lives here rather than as a second argument because "which column" and "does it
   *  launch" are two facts about the SAME button, and a `launches: boolean` parameter
   *  beside a destination parameter is two arguments that can disagree. */
  launches?: boolean;
}


/**
 * Escape a value going into an XML-ish ATTRIBUTE of a prompt-injected block.
 *
 * `expandMentions` gets away without this by only ever interpolating names the
 * token grammar can carry (`[a-z0-9-]`), which excludes every tag-unsafe
 * character by construction. A **Task title is free text**: `clean_title`
 * collapses whitespace, caps at 80 chars and strips one MATCHING SURROUNDING
 * quote pair, so inner quotes, `<` and `>` survive into `TaskRow.title`.
 * Unescaped, a title of `x" onload="boom` would close the attribute and add one,
 * and a first line containing `</task>` would end the block early and let the
 * rest of the line out of it. Both are reachable from a card a harness tool
 * created, so this is an injection point and not a formatting nicety.
 */
export function escapeAttr(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

/**
 * THE INVERSE of [`escapeAttr`], and EXPORTED for the `<taskmention>` reader in
 * `lib/skills.ts` (Task 4). That block escapes its free-text title at the
 * injection point, so the display-side split has to undo it — a chip that showed
 * `&lt;/taskmention&gt;` where the user's own card says `</taskmention>` would be
 * worse than one that showed the raw text.
 *
 * Exporting it is the reason there is ONE escape rule per block family rather
 * than two, which is the whole argument this module's header makes about
 * `escapeAttr` itself. The order matters and is the exact inverse: `&` LAST on
 * the way out, FIRST on the way back, or `&amp;lt;` would decode to `&lt;`
 * instead of `<`.
 */
export function unescapeAttr(value: string): string {
  return value
    .replace(/&quot;/g, '"')
    .replace(/&gt;/g, ">")
    .replace(/&lt;/g, "<")
    .replace(/&amp;/g, "&");
}

/** One `<task>` launch block parsed out of a user message for display. */
export interface ParsedTaskBlock {
  id: string;
  stage: string;
  title: string;
  artifacts: string[];
  body: string;
}

const TRAILING_TASK_BLOCK_RE =
  /<task id="([^"]*)" stage="([^"]*)" title="([^"]*)">\n([\s\S]*?)<\/task>\s*$/;
const ARTIFACTS_LINE_RE = /^<artifacts>([^<]*)<\/artifacts>(?:\n|$)/;

/**
 * Split a trailing `<task …>…</task>` launch block off a user message for
 * display-only card rendering (the persisted/sent message text is unchanged).
 *
 * Mirrors `splitMentionBlocks`'s no-loss policy: if there is more than one
 * `<task` opening tag or anything follows `</task>`, returns `{ text, task: null }`
 * verbatim so no prose can ever be silently dropped.
 */
export function splitTaskBlock(text: string): {
  text: string;
  task: ParsedTaskBlock | null;
} {
  const opens = (text.match(/<task[ >/]/g) ?? []).length;
  if (opens !== 1) return { text, task: null };
  const match = TRAILING_TASK_BLOCK_RE.exec(text);
  if (!match) return { text, task: null };

  let inner = match[4].replace(/\n$/, "");
  let artifacts: string[] = [];
  const artMatch = ARTIFACTS_LINE_RE.exec(inner);
  if (artMatch) {
    artifacts = artMatch[1]
      .split(",")
      .map((k) => unescapeAttr(k.trim()))
      .filter((k) => k !== "");
    inner = inner.slice(artMatch[0].length);
  }
  const body = inner.replace(/&lt;\/task>/gi, "</task>").trim();
  const prefix = text.slice(0, match.index).replace(/\s+$/, "");

  return {
    text: prefix,
    task: {
      id: unescapeAttr(match[1]),
      stage: unescapeAttr(match[2]),
      title: unescapeAttr(match[3]),
      artifacts,
      body,
    },
  };
}

/**
 * The `<task>` block: open, self-contained, LAST in the message — the
 * `<skill>` shape (`lib/skills.ts`'s `buildBlock`), no nesting, no fence. The
 * title is an ATTRIBUTE and is escaped; the body is element content, where the
 * one sequence that matters is the one that could close the tag early.
 *
 * The title is carried ONCE, in the attribute. It used to be echoed as the first
 * line of element content too, and `body` fell back to the title when the card
 * had none — so a one-line card reached the model with its sentence TWICE, both
 * copies the same text. That read as two fields agreeing, which is a worse signal
 * than an empty body: it implies there IS a body and it happens to be the title.
 * A body-less card now has an empty element body, which is the truth.
 *
 * ## The `<artifacts>` line (issue #180 D2)
 *
 * `artifactKeys` are the card's artifact KEY NAMES — `TaskCardView.artifactKeys`,
 * D1's keys-only board payload. A Session started from a card cannot otherwise
 * learn that a `research` document exists: the names are what a `get_artifact`
 * call takes, so an unlisted artifact is an artifact the model will never read
 * (spec §5). The line sits between the open tag and the body — the list frames
 * the card, it does not follow its prose.
 *
 * **Absent entirely when the card has no artifacts.** `<artifacts></artifacts>`
 * would assert "there is an artifact list and it is empty", where the truth is
 * "nobody has written one"; spec §5 names that distinction and the empty element
 * is the wrong side of it. The default `[]` keeps every existing caller and fixture
 * (a fresh draft card has no artifacts) byte-identical to the pre-D2 output.
 */
export function taskBlock(
  task: TaskRow,
  artifactKeys: readonly string[] = [],
): string {
  const open =
    `<task id="${escapeAttr(task.id)}" stage="${escapeAttr(task.stageSlug)}"` +
    ` title="${escapeAttr(task.title)}">`;
  // Keys through `escapeAttr` like every other value that enters the block. The
  // key grammar (`[a-z0-9][a-z0-9-]{0,39}`, ADR 0100) already excludes anything
  // tag-unsafe — the same split `escapeAttr`'s doc makes for Mentions — but the
  // value arrives from a `String` column through a wire type, and this module
  // escapes unconditionally rather than trusting a grammar two layers away.
  const artifacts =
    artifactKeys.length === 0
      ? ""
      : `<artifacts>${artifactKeys.map(escapeAttr).join(", ")}</artifacts>`;
  const body = task.body?.replace(/<\/task>/gi, "&lt;/task>");
  // An empty element when there is no body, rather than an element holding one
  // blank line: the blank line is whitespace the model has to explain to itself.
  // Same rule for the artifacts line: no keys, no line, no newline.
  if (body) return `${open}\n${artifacts}${artifacts ? "\n" : ""}${body}\n</task>`;
  return artifacts ? `${open}\n${artifacts}\n</task>` : `${open}\n</task>`;
}

/**
 * The pre-expansion HEAD of a launch message: the column's extra prompt, then the
 * instruction line, then the destination's `$skill` token, and NOTHING else.
 * Exported so a test can read it directly; production builds a message through
 * [`buildLaunchMessage`] — which is its only production consumer, so the export is
 * "one caller plus the test that pins it", not a shared utility.
 *
 * It used to be `headOfMode`, on the stated grounds that the name was load-bearing
 * because `taskPrompt.test.ts` reads it to pin what `expand` receives. That argument
 * was never true: the pin imports whatever the function is called, and it pins
 * `expand`'s ARGUMENT, not this identifier. A name that says "mode" in the one file
 * whose whole job is precision — where the mode table was DELETED and a destination
 * row replaced it — is a lie the next reader has to un-learn, so it is now
 * `headOfLaunch` and the pin's content is unchanged.
 *
 * What the name must keep saying is the SHAPE: this is the head, i.e. the half that
 * goes through `expand`, as opposed to the `<task>` block that never does.
 *
 * The instruction sentence is built from the Stage's own label (spec §6.1), and a
 * destination with no skill contributes no token.
 *
 * ## The extra prompt is FIRST, and it is inside the expansion
 *
 * `promptPrefix` precedes the instruction, not the block: the settled design is "1
 * Skill per column, PLUS a per-column extra-prompt field **prepended before the Skill
 * launch**", so the column's framing is the first thing the model reads and the Skill
 * token is what that framing is framing. The separator is `\n\n` — the same one
 * `buildLaunchMessage` uses between head and block, one shape for "two parts of one
 * message" spelled twice. A prefix that is `null`, `""` or whitespace-only contributes
 * NO bytes at all (not a blank line, not a separator): every existing column holds
 * NULL, so the byte-identical-ness of the common case is the compatibility promise.
 *
 * It is therefore part of what `expand` is handed, and that is a decision, not a
 * consequence. **The asymmetry to keep in mind: the prefix is AUTHOR text and expands;
 * the `<task>` block is CARD text and never does.**
 *  - the prefix is written by the same person who picks the column's Skill, in the
 *    Stage editor, as CONFIGURATION for every Session this column will ever start. A
 *    prefix that says `use $implement here` means it, and it would be a mystery for a
 *    column that can NAME a Skill in a dropdown to be unable to name one in prose —
 *    the `$skill` token this function itself emits expands by exactly the same rule.
 *  - a Task title is free text a harness tool can write, so the block is appended
 *    AFTER expansion (see [`buildLaunchMessage`]) and a card titled `$some-skill` can
 *    never inject a skill block. That property is unchanged here, and the two pins
 *    live side by side in `taskPrompt.test.ts` precisely so the asymmetry reads as
 *    deliberate: one case asserts the prefix's `$foo` DID expand, the next asserts a
 *    title's `$foo` did NOT.
 *
 * So: if you are tempted to "harden" this by moving the prefix after `expand` returns,
 * you have not closed a hole, you have turned off the feature — and
 * `taskPrompt.test.ts`'s spy pin on `expand`'s argument will say so.
 */
export function headOfLaunch(destination: TaskLaunchDestination): string {
  const instruction = `Let's work on ${destination.label}.`;
  const head =
    destination.onEnterSkill === null
      ? instruction
      : `${instruction}\n\n$${destination.onEnterSkill}`;
  // Trimmed here rather than at the writer: `StageRow`'s `<Input>` stores what was
  // typed and `set_stage_prompt_prefix` stores what it is given, so the cell keeps
  // trailing whitespace a person left by pressing Enter, and the launch is the one
  // place that has to decide what the model sees. `trim()` on a null-ish value would
  // throw, hence the `?? ""` — and an empty trimmed result contributes nothing.
  const prefix = destination.promptPrefix?.trim() ?? "";
  return prefix === "" ? head : `${prefix}\n\n${head}`;
}

/**
 * The WHOLE first message for launching a card as a Session.
 *
 * ## Why `expand` is a parameter and the block is appended after it
 *
 * The `<task>` block must NEVER pass through `expandMentions`, and that is a
 * security property, not tidiness. A Task title is free text — a harness tool, or
 * a person typing `$deploy` into a card body, can put a real Mention token in it —
 * and `expandMentions` expands every token it finds with no idea what it is
 * inside. Handing it the finished message would therefore let a card titled
 * `$some-skill` inject a skill block into a Session nobody asked for. This is the
 * same reason `NewTaskDialog` appends its block AFTER expansion rather than
 * composing first.
 *
 * So the order is enforced HERE and is not available to get wrong at a call site:
 * `expand` sees the head (extra prompt + instruction + token) and nothing else; the
 * block is concatenated after its return value. Passing the whole message to `expand`
 * is structurally impossible from this function — which is what `taskPrompt.test.ts`
 * pins with a spy that asserts its argument carries no `<task`.
 *
 * Note which half of the head DOES expand: the column's `promptPrefix` rides inside
 * `expand`'s argument, because it is author-written Stage configuration and not card
 * content. The rule this function enforces is about the BLOCK, not about "everything
 * but the skill token" — see [`headOfLaunch`] for the author/card asymmetry and for the
 * two pins that keep it from being mistaken for a bug.
 *
 * `expand` is a parameter rather than an import of `expandMentions` for the same
 * reason the block builder moved here at all: expansion needs the Space's skill /
 * agent catalogs, and this module is pure (no store, no fetch — and
 * `layerBoundary.test.ts` keeps it that way). The caller supplies the catalogs it
 * already holds.
 *
 * ## The BLOCK is the last thing in the message, and that is the whole shape
 *
 * It used to be followed by a trailer telling the model the session `ready`
 * convention existed — a todo item whose content was the single word `ready`. That
 * sentence is gone with the convention: readiness is the `sessions.ready` column now,
 * written by the `mark_done` host verb, so no launch message has to teach a model a
 * word and the block's closer is genuinely the end of the message.
 *
 * Note what that removal does NOT touch. The property the block-last pins guard is
 * that the block is appended AFTER expansion so a card titled `$deploy` cannot inject
 * a skill — a claim about the EXPANDER's argument, not about who is last. Dropping a
 * static trailer after the block leaves that argument exactly as it was, and the spy
 * case in `taskPrompt.test.ts` keeps pinning it.
 */
export function buildLaunchMessage(
  task: TaskRow,
  destination: TaskLaunchDestination,
  expand: (text: string) => string,
  artifactKeys: readonly string[] = [],
): string {
  const head = expand(headOfLaunch(destination));
  return `${head}\n\n${taskBlock(task, artifactKeys)}`;
}

