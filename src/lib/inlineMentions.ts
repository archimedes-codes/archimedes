export type InlineMentionKind =
  | "text"
  | "skill"
  | "agent"
  | "mcp"
  | "command"
  | "file";

export interface InlineMentionSegment {
  kind: InlineMentionKind;
  text: string;
}

const SKILL_RE = /^\$([a-z0-9]+(?:-[a-z0-9]+)*)$/;
const AGENT_RE = /^@([a-z0-9]+(?:-[a-z0-9]+)*)$/;
const MCP_RE = /^#([a-z0-9]+(?:-[a-z0-9]+)*)$/;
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
  if (MCP_RE.test(core) && HAS_LETTER_RE.test(core)) {
    return { kind: "mcp", core, tail };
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
 * `@agent`, `#mcp`, `/command`, and file paths) while preserving EVERY character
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

  // Walk whitespace runs and non-whitespace words sequentially so the exact
  // `(^|\s)` left boundary holds for every mention kind.
  const parts = text.split(/(\s+)/);
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i]!;
    if (part === "") continue;
    if (/^\s+$/.test(part)) {
      push("text", part);
      continue;
    }
    const { kind, core, tail } = classifyWord(part);
    push(kind, core);
    if (tail) push("text", tail);
  }

  return segments;
}
