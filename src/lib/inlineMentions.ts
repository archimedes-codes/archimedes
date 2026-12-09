export type InlineMentionKind =
  | "text"
  | "skill"
  | "agent"
  | "command"
  | "file"
  | "task";

export interface InlineMentionSegment {
  kind: InlineMentionKind;
  text: string;
}

const SKILL_RE = /^\$([a-z0-9]+(?:-[a-z0-9]+)*)$/;
const AGENT_RE = /^@([a-z0-9]+(?:-[a-z0-9]+)*)$/;
// The `#` Task Mention chip (Task 4): `#t12` AND the bare `#12` both chip, so
// the two spellings the picker offers read identically in the overlay and in a
// sent bubble. The grammar is the shared mention charset — no hyphen can occur
// in a card number, but the shape is kept identical to `SKILL_RE`/`AGENT_RE`
// because ADR 0031 invariant 3 forbids giving one prefix its own token shape.
const TASK_RE = /^#([a-z0-9]+(?:-[a-z0-9]+)*)$/;
const COMMAND_RE = /^\/([a-z][a-z0-9-]*)$/;
const HAS_LETTER_RE = /[a-z]/;
const URL_RE = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//;
const ACTIVE_FILE_QUERY_RE = /^\?[A-Za-z0-9._/~-]+$/;
// Explicit path prefixes (`~/…`, `./…`, `../…`, `/dir/…`), multi-segment paths
// (`a/b/c`), or two-segment paths ending in a file extension / dotfile
// (`src/App.tsx`, `foo/.env`). Avoids false positives on English slash pairs
// like `missing/malformed` or `true/false`.
const SLASH_PATH_RE =
  /^(?:(?:~\/|\.\.?\/|\/[A-Za-z0-9._-]+\/)[A-Za-z0-9._/@-]+|[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+\/[A-Za-z0-9._/@-]+|[A-Za-z0-9._-]+\/(?:\.[A-Za-z0-9._-]+|[A-Za-z0-9._-]+\.[A-Za-z0-9]+))$/;
const BARE_FILE_RE =
  /^[A-Za-z_][A-Za-z0-9._-]*\.(?:ts|tsx|js|jsx|mjs|cjs|rs|py|go|rb|java|c|cpp|h|hpp|cs|php|swift|kt|md|mdx|txt|json|yaml|yml|toml|xml|html|css|scss|less|sql|sh|bash|zsh|lock|env|svg|png|jpg|jpeg|webp|pdf|log|csv|ini|cfg|conf|vue|svelte|astro|graphql|proto|tf|nix|lua|zig|ex|exs|erl|hs|ml|r|jl|dart|scala|clj|vim|el)$/i;

const TRAILING_PUNCT_RE = /[.,;:!?)}\]]+$/;

/**
 * A COMPLETE `[image #N]` attachment marker — the machine-inserted delimiters
 * `imageMarker()` writes (`lib/chatAttachments.ts`), which is the ONE owner of
 * the spelling. Nothing inside the brackets is ever a mention: the `#N` there is
 * a picture's ordinal in staging order, not a card number.
 *
 * WHY THE CHIP PASS NEEDS ITS OWN MASK. `expandDraftMentions` already masks
 * these before expanding (`lib/expandComposerDraft.ts`), so a marker never
 * became an expanded `<taskmention>` block — but the RENDER pass reads this
 * tokenizer directly, off the raw draft, and so disagreed with it: a draft that
 * SENT correctly still painted a task chip over its own image marker, in the
 * composer overlay AND in every sent bubble. Same fact, two passes, one masked
 * and one not.
 *
 * A marker the user is still TYPING is deliberately NOT inert: `[image #3` with
 * the caret inside it has no closing bracket, so it falls through and `#3` chips
 * like any other `#` token — which is the shape `chatAttachments.ts` documents
 * as a real open token (`{prefix: "#", remainder: "3"}`), and the picker must
 * still open on it.
 */
const IMAGE_MARKER_SPAN_RE = /\[image #\d+\]/;

/**
 * The inert stand-in a masked marker takes for the duration of the walk.
 * U+E000 is a Private Use Area code point, the same one
 * `expandDraftMentions` uses for the same purpose — the two passes now mask the
 * same spans with the same sentinel, which is what keeps them from disagreeing
 * again.
 */
const MARKER_PLACEHOLDER = "\uE000";

function classifyWord(raw: string): { kind: InlineMentionKind; core: string; tail: string } {
  if (URL_RE.test(raw)) {
    return { kind: "text", core: raw, tail: "" };
  }

  // Strip trailing sentence punctuation (e.g. `src/App.tsx,` or `@explore.`)
  // so punctuation stays unstyled text outside the chip.
  const punctMatch = raw.match(TRAILING_PUNCT_RE);
  const tail = punctMatch ? punctMatch[0] : "";
  const core = tail ? raw.slice(0, -tail.length) : raw;

  if (core.length === 0) {
    return { kind: "text", core: raw, tail: "" };
  }

  if (SKILL_RE.test(core) && HAS_LETTER_RE.test(core)) {
    return { kind: "skill", core, tail };
  }
  if (AGENT_RE.test(core) && HAS_LETTER_RE.test(core)) {
    return { kind: "agent", core, tail };
  }
  // NO `HAS_LETTER_RE` guard here, and the asymmetry with `@` is deliberate: a
  // card token is a NUMBER, so `#3` is a real token and requiring a letter would
  // leave the bare spelling unchipped while `#t3` chipped — two renderings of one
  // token in one draft.
  if (TASK_RE.test(core)) {
    return { kind: "task", core, tail };
  }
  if (COMMAND_RE.test(core)) {
    return { kind: "command", core, tail };
  }
  if (
    ACTIVE_FILE_QUERY_RE.test(core) ||
    SLASH_PATH_RE.test(core) ||
    BARE_FILE_RE.test(core)
  ) {
    return { kind: "file", core, tail };
  }

  return { kind: "text", core: raw, tail: "" };
}

/**
 * Splits a prompt string into plain-text and inline-mention segments (`$skill`,
 * `@agent`, `/command`, and file paths) while preserving EVERY character
 * and whitespace byte-for-byte (`segments.map(s => s.text).join("") === text`).
 */
export function tokenizeInlineMentions(text: string): InlineMentionSegment[] {
  if (text === "") return [];

  const segments: InlineMentionSegment[] = [];
  const push = (kind: InlineMentionKind, value: string) => {
    if (value === "") return;
    const prev = segments[segments.length - 1];
    if (kind === "text" && prev?.kind === "text") {
      prev.text += value;
    } else {
      segments.push({ kind, text: value });
    }
  };

  // MASK THE MARKERS FIRST, then walk. The order IS the fix: a marker spans a
  // SPACE (`[image #3]`), so a walk that splits on whitespace never sees it as
  // one word — `[image` and `#3]` arrive as two parts, and `#3` classifies as a
  // task chip. Masking first replaces each complete marker with ONE inert
  // placeholder holding no space, so the walk carries it as a single part and
  // the restore below puts the original text back.
  const markers: string[] = [];
  const masked = text.replace(IMAGE_MARKER_SPAN_RE, (marker) => {
    markers.push(marker);
    return MARKER_PLACEHOLDER;
  });

  // Walk whitespace runs and non-whitespace words sequentially so the exact
  // `(^|\s)` left boundary holds for every mention kind.
  const parts = masked.split(/(\s+)/);
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i]!;
    if (part === "") continue;
    if (/^\s+$/.test(part)) {
      push("text", part);
      continue;
    }
    // A word CONTAINING a placeholder is inert text — the masking pass above put
    // it there, so nothing inside it may classify. (Reachable only when a
    // placeholder survives into a word alongside other characters, which today
    // it cannot: the placeholder holds no space. Kept so a future marker shape
    // that CAN abut a word cannot silently chip inside it.)
    if (part.includes(MARKER_PLACEHOLDER)) {
      push("text", part);
      continue;
    }
    const { kind, core, tail } = classifyWord(part);
    push(kind, core);
    if (tail) push("text", tail);
  }

  // RESTORE. A placeholder that reaches here is one this function inserted, so
  // swapping it back is lossless; a user-typed placeholder would be restored to
  // itself and change nothing. Every character of the input survives, which is
  // the contract this file's `join("") === text` pin asserts.
  if (markers.length === 0) return segments;
  let at = 0;
  for (const segment of segments) {
    segment.text = replacePlaceholders(segment.text, () =>
      at < markers.length ? markers[at++]! : MARKER_PLACEHOLDER,
    );
  }
  return segments;
}

/**
 * `String.prototype.replaceAll` with one callback per hit — written by hand
 * because the project's TS `lib` is below `es2021`, so `replaceAll` does not
 * type-check here (`TS2550`). `vitest` transpiles WITHOUT type-checking, so a
 * test run stays green on it and only `pnpm build` catches it.
 */
function replacePlaceholders(value: string, next: () => string): string {
  const pieces = value.split(MARKER_PLACEHOLDER);
  if (pieces.length === 1) return value;
  return pieces
    .map((piece, i) => (i === 0 ? piece : next() + piece))
    .join("");
}
