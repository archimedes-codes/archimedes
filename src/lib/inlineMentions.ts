export type InlineMentionKind =
  | "text"
  | "skill"
  | "agent"
  | "command"
  | "file"
  | "task"
  | "image";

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
 * The CURRENT spelling, `[image-N]`, plus any trailing sentence punctuation it is
 * followed by.
 *
 * WHY THE TAIL IS CAPTURED AND WHY THIS SITS BEFORE THE PUNCT STRIP. The walk
 * hands `classifyWord` one WORD, and `[image-1]` is one word (no space inside) —
 * but `TRAILING_PUNCT_RE` matches `]`, so a sentence-final marker arrives as
 * `[image-1].` and the strip would run first, leaving `[image-1` as the core.
 * That core matches neither the bare arm nor the legacy arm, so the OBVIOUS fix
 * — `/^\[image-\d+\]$/` tested on `raw` with `tail: ""` — is anchored at `$` and
 * a sentence-final marker then chips NOTHING AT ALL. This pattern captures the
 * punct RUN instead, and the arm below hands it back as TEXT rather than absorbing
 * it into the chip.
 *
 * The other variant that was measured and rejected: a group capturing the MARKER
 * (`/^\[image-(\d+)\]…/` with `core: m[1]`), which puts the digits in the chip and
 * drops the brackets.
 *
 * Anchored on BOTH ends, so it can shadow no other arm: a `[`-leading file path
 * or a hyphenated filename is not `[image-<digits>]` and nothing else.
 */
const BRACKETED_IMAGE_MARKER_RE = /^\[image-\d+\]([.,;:!?)}\]]*)$/;

/**
 * The BARE marker spelling, `image-N`, as a whole word. Anchored, because the
 * walk hands `classifyWord` one word at a time and a marker welded to a word
 * (`gpt-image-1`, `hero-image-1.png`) must NOT chip.
 *
 * v0.19.1's spelling, still READ (D3) — it is no longer what the writer emits.
 */
const BARE_IMAGE_MARKER_RE = /^image-\d+$/;

/**
 * The RETIRED `[image #N]` spelling, matched as one part by the split below.
 *
 * v0.19.0 shipped with it, so drafts, queued prompts and sent messages in the
 * wild still carry it and must keep their chip. It is claimed BEFORE the walk
 * classifies anything, which is the whole reason it exists: that marker spans a
 * space, so a whitespace-only split would hand the walk `[image` and `#3]` as two
 * words and the `#3` would read as a Task card — the original defect.
 *
 * Its brackets are DROPPED on the way out (the chip reads `image-3`, like a
 * marker the writer emits today): they were syntax for the `#` inside, and the
 * reader no longer needs them. Display only — stored and sent text is untouched.
 */
const LEGACY_MARKER_RE = /^\[image #\d+\]$/;

function classifyWord(raw: string): { kind: InlineMentionKind; core: string; tail: string } {
  if (URL_RE.test(raw)) {
    return { kind: "text", core: raw, tail: "" };
  }

  // BEFORE the punct strip: the bracketed form is self-delimiting, so it is matched
  // on `raw` and the trailing punct run is handed back as TEXT rather than absorbed
  // into the chip. `TRAILING_PUNCT_RE` matches `]`, so without this arm a
  // sentence-final `[image-1].` reaches the strip and comes out as `[image-1`,
  // which no chip regex accepts — see `BRACKETED_IMAGE_MARKER_RE`.
  const bm = raw.match(BRACKETED_IMAGE_MARKER_RE);
  if (bm) {
    const tail = bm[1] ?? "";
    return { kind: "image", core: raw.slice(0, raw.length - tail.length), tail };
  }

  // Strip trailing sentence punctuation (e.g. `src/App.tsx,` or `@explore.`)
  // so punctuation stays unstyled text outside the chip.
  const punctMatch = raw.match(TRAILING_PUNCT_RE);
  const tail = punctMatch ? punctMatch[0] : "";
  const core = tail ? raw.slice(0, -tail.length) : raw;

  if (core.length === 0) {
    return { kind: "text", core: raw, tail: "" };
  }

  // The bare `image-N` marker (v0.19.1's spelling — still READ, D3). A WHOLE WORD
  // only: the walk hands us one word at a time, so `gpt-image-1` and
  // `hero-image-1.png` arrive as single words that this anchored shape does NOT
  // match — they are one token, not a marker beside one. (Measured; see
  // `IMAGE_MARKER_RE`'s note on what boundaries cannot fix.)
  if (BARE_IMAGE_MARKER_RE.test(core)) {
    return { kind: "image", core, tail };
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

  // Split on whitespace OR on a retired `[image #N]` marker. The alternation is
  // the whole trick for the OLD spelling: that marker spans a space, so a
  // whitespace-only split would hand the walk `[image` and `#3]` as two words and
  // the `#3` would classify as a Task chip (the original defect). Matching the
  // marker as one alternative keeps it in ONE part.
  //
  // The BARE `image-N` spelling needs none of this — it is a single word with no
  // space inside it, so the walk delivers it whole and `classifyWord` chips it.
  const parts = text.split(/(\s+|\[image #\d+\])/);
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i]!;
    if (part === "") continue;
    if (/^\s+$/.test(part)) {
      push("text", part);
      continue;
    }
    if (LEGACY_MARKER_RE.test(part)) {
      // A retired marker, chipped as-is. The brackets stay: this file's
      // byte-for-byte contract (`join("") === text`) is the stronger claim, and
      // quietly rewriting text the user can see is the kind of lie a renderer
      // should not tell. NEW markers never carry brackets, so this only affects
      // text that really does contain them.
      push("image", part);
      continue;
    }
    const { kind, core, tail } = classifyWord(part);
    push(kind, core);
    if (tail) push("text", tail);
  }

  return segments;
}
