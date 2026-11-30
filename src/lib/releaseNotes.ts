/**
 * Release notes are GitHub markdown, so a relative link in a release body
 * (`[Guide](docs/guide.md)`) names a file in that repository. `AgentMarkdown`
 * hands every link to `OpenAnchor`, which opens it as a LOCAL path, so the
 * relative form has to be resolved before it is rendered.
 *
 * This answers ONE destination at a time. It is called by the markdown renderer
 * for real link nodes only, so it never sees a code span or a code block: those
 * parse to no link and are untouched by construction. (A text-level rewrite was
 * tried first and rewrote link-shaped text inside code samples.)
 *
 * Scoped to the release notes on purpose: the transcript and the Task artifact
 * share `AgentMarkdown` and have no release to resolve against.
 */

/** `https://github.com/<owner>/<repo>/releases/tag/v<version>` → its parts. */
const RELEASE_PAGE = /^https:\/\/github\.com\/([^/]+)\/([^/]+)\/releases\/tag\/(v[^/?#]+)/;

/** A destination that already names a scheme (`https:`, `mailto:`, `javascript:`…). */
const HAS_SCHEME = /^[a-z][a-z0-9+.-]*:/i;

/**
 * The href to render for one release-note link destination, given the release
 * page it was published on.
 *
 * - An absolute URL, a fragment, or a protocol-relative URL is returned as written.
 * - A relative path resolves to its file in the release's repository at the tag.
 * - A root-relative path resolves against the GitHub host.
 * - A relative path with NO GitHub release to resolve against returns `null`:
 *   the caller renders no anchor, because nothing here can answer a repo path.
 */
export function resolveReleaseNotesHref(dest: string, releaseUrl: string | null): string | null {
  if (HAS_SCHEME.test(dest) || dest.startsWith("#") || dest.startsWith("//")) {
    return dest;
  }
  const match = releaseUrl ? RELEASE_PAGE.exec(releaseUrl) : null;
  if (!match) return null;
  const [, owner, repo, tag] = match;
  if (dest.startsWith("/")) return `https://github.com${dest}`;
  return `https://github.com/${owner}/${repo}/blob/${tag}/${dest}`;
}
