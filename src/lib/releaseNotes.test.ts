import { describe, expect, it } from "vitest";
import { resolveReleaseNotesLinks } from "./releaseNotes";

const RELEASE = "https://github.com/acme/archimedes/releases/tag/v0.2.0";

describe("resolveReleaseNotesLinks", () => {
  it("resolves a relative file link against the release tag's tree on GitHub", () => {
    expect(resolveReleaseNotesLinks("See [the guide](docs/guide.md).", RELEASE)).toBe(
      "See [the guide](https://github.com/acme/archimedes/blob/v0.2.0/docs/guide.md).",
    );
  });

  it("resolves a root-relative link against the repository's GitHub root", () => {
    expect(resolveReleaseNotesLinks("[wiki](/acme/archimedes/wiki)", RELEASE)).toBe(
      "[wiki](https://github.com/acme/archimedes/wiki)",
    );
  });

  it("leaves an absolute http(s) link exactly as written", () => {
    const text = "[changes](https://example.com/changelog)";
    expect(resolveReleaseNotesLinks(text, RELEASE)).toBe(text);
  });

  it("leaves a mailto link exactly as written", () => {
    const text = "[mail](mailto:dev@example.com)";
    expect(resolveReleaseNotesLinks(text, RELEASE)).toBe(text);
  });

  it("leaves a fragment-only link alone, since it names no file to resolve", () => {
    const text = "[up](#what-changed)";
    expect(resolveReleaseNotesLinks(text, RELEASE)).toBe(text);
  });

  it("keeps a relative link's fragment when it resolves", () => {
    expect(resolveReleaseNotesLinks("[s](docs/guide.md#setup)", RELEASE)).toBe(
      "[s](https://github.com/acme/archimedes/blob/v0.2.0/docs/guide.md#setup)",
    );
  });

  it("does not touch link-looking text inside a code fence", () => {
    const text = "```md\n[guide](docs/guide.md)\n```";
    expect(resolveReleaseNotesLinks(text, RELEASE)).toBe(text);
  });

  it("reduces a relative link to its label when there is no release URL to resolve against", () => {
    // Nothing on this machine can answer a repo path, so a live anchor here would
    // open a local file. The words survive; the link does not.
    expect(resolveReleaseNotesLinks("See [the guide](docs/guide.md).", null)).toBe(
      "See the guide.",
    );
  });

  it("keeps absolute links when there is no release URL", () => {
    const text = "[changes](https://example.com/changelog)";
    expect(resolveReleaseNotesLinks(text, null)).toBe(text);
  });

  it("reduces a relative link to its label when the release is not a GitHub release page", () => {
    expect(
      resolveReleaseNotesLinks(
        "[guide](docs/guide.md)",
        "https://releases.example.com/v0.2.0",
      ),
    ).toBe("guide");
  });
});
