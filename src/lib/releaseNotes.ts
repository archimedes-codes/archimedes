/**
 * Release notes are GitHub markdown, so a relative link in a release body
 * (`[Guide](docs/guide.md)`) means a file in that repository. `AgentMarkdown`
 * hands every link to `OpenAnchor`, which opens it as a LOCAL path, so the
 * relative form has to be resolved here, before the body is rendered.
 *
 * It is a pure pre-pass over the text, and it touches ONLY the destination of an
 * inline link that is relative: absolute URLs (`https:`, `mailto:`), fragments
 * and fenced code pass through untouched. Scoped to the release notes on purpose:
 * the transcript and the Task artifact share `AgentMarkdown` and have no release
 * to resolve against.
 */

/** `https://github.com/<owner>/<repo>/releases/tag/v<version>` → its parts. */
const RELEASE_PAGE = /^https:\/\/github\.com\/([^/]+)\/([^/]+)\/releases\/tag\/(v[^/?#]+)/;

/** A fenced code block: its lines are never rewritten. */
const FENCE = /^(\s*)(`{3,}|~{3,})/;

/** An inline link or image `[label](destination)`. The destination stops at the first space or `)`. */
const INLINE_LINK = /(!?\[([^\]\n]*)\]\()([^)\s]+)([^)\n]*\))/g;

/** A destination that already names a scheme (`https:`, `mailto:`, `javascript:`…). */
const HAS_SCHEME = /^[a-z][a-z0-9+.-]*:/i;

/**
 * Rewrites each relative link destination in `text` to the GitHub URL it names,
 * given the release page it was published on. Returns `text` unchanged when there
 * is no GitHub release to resolve against.
 */
export function resolveReleaseNotesLinks(text: string, releaseUrl: string | null): string {
  const match = releaseUrl ? RELEASE_PAGE.exec(releaseUrl) : null;
  const repoRoot = match ? `https://github.com/${match[1]}/${match[2]}` : null;
  const tag = match ? match[3] : null;

  let inFence = false;
  return text
    .split("\n")
    .map((line) => {
      const fence = FENCE.exec(line);
      if (fence) {
        inFence = !inFence;
        return line;
      }
      if (inFence) return line;
      return line.replace(
        INLINE_LINK,
        (whole, open: string, label: string, dest: string, close: string) => {
          if (HAS_SCHEME.test(dest) || dest.startsWith("#") || dest.startsWith("//")) {
            return whole;
          }
          // Nothing on this machine can answer a repo path. Keep the words and drop
          // the link, so no anchor is rendered that would open a local file.
          if (repoRoot === null || tag === null) return label;
          const resolved = dest.startsWith("/")
            ? `https://github.com${dest}`
            : `${repoRoot}/blob/${tag}/${dest}`;
          return `${open}${resolved}${close}`;
        },
      );
    })
    .join("\n");
}
