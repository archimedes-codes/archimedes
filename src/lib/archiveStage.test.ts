import { describe, expect, it } from "vitest";

import { ARCHIVE_STAGE_SLUG } from "./archiveStage";

/**
 * The TS half of ADR 0124's one-slug rule.
 *
 * The Rust half is `the_archive_slug_constant_is_the_one_slug_a_slug_may_name` in
 * `src-tauri/src/storage/db/tests/archive.rs`, which asserts `ARCHIVE_SLUG` equals the
 * literal `"archive"`. These two tests are the whole cross-language guarantee, and they
 * are deliberately NOT wired to each other by a source-text grep:
 * `src/lib/ipc/events.test.ts:16-24` records that shape (`readFileSync("src-tauri/…")`
 * scanning Rust source from a TS test) as RETIRED — unsound when one side has no
 * counterpart to match. Each side pins its own literal against the same string, so a
 * rename on either side reddens its own side and NAMES the literal in the failure.
 *
 * WHY THE TEST LITERALLY RE-TYPES `"archive"` AND NEVER COMPARES THE TWO CONSTANTS.
 * `expect(ARCHIVE_STAGE_SLUG).toBe(ARCHIVE_STAGE_SLUG)` passes on a constant set to
 * `"archive"`, on one set to `"Archive"`, and on one set to `""` — a pin that reads the
 * constant cannot fail, which is the "pin that passes on the broken thing" shape this
 * repo refuses. The value below is typed by hand, so the ONLY way it goes red is a
 * renamed constant, and the message says which side to look at.
 */
describe("ARCHIVE_STAGE_SLUG — the one slug a board may key off (ADR 0124)", () => {
  it("is exactly the string `archive`, pinned against the literal and not against itself", () => {
    // The literal is hand-typed on purpose — see the header. Rust's twin test asserts
    // the same string against `ARCHIVE_SLUG` in `src-tauri/src/storage/db/archive.rs`.
    expect(ARCHIVE_STAGE_SLUG).toBe("archive");
    // The LABEL is "Archive" and the SLUG is "archive": the match is on the slug, and
    // a column a person labelled `Archive` under some other slug is user data, not the
    // fixture. Rust pins the same distinction (`!is_archive_slug("Archive")`).
    expect(ARCHIVE_STAGE_SLUG).not.toBe("Archive");
    // AND NOTHING ELSE, deliberately. This used to carry a third line,
    // `expect(ARCHIVE_STAGE_SLUG.toLowerCase()).toBe(ARCHIVE_STAGE_SLUG)`, and it was
    // deleted rather than fixed because it could not fail for any value that matters: it
    // reads a constant back through a function and compares the result to the same
    // constant, so it passes on `"archive"` and on `""` — and on ANY already-lowercase
    // rename, which is the class of rename that actually happens (`"archived"`,
    // `"archive_stage"`) — while the value it would reject, `"Archive"`, is the one the
    // line above already refuses. A line that is green for every lowercase value and red
    // only for a value no other line permits is the "pin that passes on the broken
    // thing" shape this repo refuses, and AGENTS.md names it as worse than no pin,
    // because a green that cannot go red is how a real pin comes to be believed. (The
    // examples in this comment used to claim it passed on `"Archive"` and `"ARCHIVE"`
    // too. It does not — `"Archive".toLowerCase()` is `"archive"`, which is not
    // `"Archive"`; re-run both through `node -e` before repeating them.) A case for a
    // lowercase-invariant would need a literal on the right-hand side to mean anything,
    // and the `toBe("archive")` above already says the only true thing there is to say.
  });
});
