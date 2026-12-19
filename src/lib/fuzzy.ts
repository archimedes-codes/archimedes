/**
 * A case-insensitive SUBSEQUENCE match (the fzf-style "fuzzy" the model
 * picker's search uses): every query character appears in the target, in
 * order — so `qwen` matches `Qwen3.8`, but `nw` does not (the `n` comes
 * after the `w`). A substring match is a special case (consecutive
 * characters are still "in order"), so this is a strict generalization.
 * An empty query matches everything (the unfiltered list).
 */
export function fuzzyMatch(needle: string, target: string): boolean {
  const n = needle.toLowerCase();
  if (n === "") return true;
  const t = target.toLowerCase();
  let i = 0;
  for (const c of n) {
    i = t.indexOf(c, i);
    if (i === -1) return false;
    i++;
  }
  return true;
}

/**
 * Score a file path against a user query so relevant filenames always rank
 * above accidental loose cross-path subsequence matches (e.g. `?census`
 * ranks `docs/agents/census.md` #1 instead of `crates/.../boundary.rs`).
 *
 * Returns `-1` when the path does not match; higher numbers are better:
 *  - 600: exact basename match (with or without extension)
 *  - 500: basename starts with query
 *  - 400: basename contains query as a contiguous substring
 *  - 300: full path contains query as a contiguous substring
 *  - 200: basename matches as a subsequence
 *  - 100: full path matches as a subsequence
 */
export function fuzzyPathScore(needle: string, path: string): number {
  const q = needle.trim().toLowerCase();
  if (q === "") return 1;
  const full = path.toLowerCase();
  if (!fuzzyMatch(q, full)) return -1;

  const slash = Math.max(full.lastIndexOf("/"), full.lastIndexOf("\\"));
  const base = slash >= 0 ? full.slice(slash + 1) : full;
  const dot = base.lastIndexOf(".");
  const stem = dot > 0 ? base.slice(0, dot) : base;

  if (base === q || stem === q) return 600;
  if (base.startsWith(q)) return 500;
  if (base.includes(q)) return 400;
  if (full.includes(q)) return 300;
  if (fuzzyMatch(q, base)) return 200;
  return 100;
}
