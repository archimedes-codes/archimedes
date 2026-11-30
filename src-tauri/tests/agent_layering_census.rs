//! THE LAYERING EDGE `agent/ → commands/`, PINNED FROM SOURCE TEXT.
//!
//! # Why this file exists
//!
//! `agent/host_tools/exec/search.rs` declares `pub(crate) const SPECSTREAM_PROVIDER_ID`
//! and `commands/search_providers.rs` aliases it
//! (`pub const SPECSTREAM_PROVIDER_ID: &str = crate::agent::host_tools::SPECSTREAM_PROVIDER_ID`).
//! That direction is legal and the reverse is not, and the argument for it was a
//! DOCBLOCK SENTENCE: production `agent/` code names `crate::commands::` zero times, so
//! the verb CANNOT name the IPC layer's const and the alias has to point the way it
//! points. Measured, true — and worth exactly nothing on its own, because the sentence
//! stays printed while the code drifts under it. If some future `agent/` file names
//! `crate::commands::`, the "why this home is legal" argument becomes false and
//! everything still compiles: the const keeps resolving, the alias keeps aliasing, and
//! the one thing that justified the arrangement is gone with no red anywhere. This file
//! turns that sentence into an assertion.
//!
//! # What is pinned, and what is NOT claimed
//!
//! **Pinned:** no `crate::commands` occurrence appears in the PRODUCTION region of any
//! `*.rs` under `src-tauri/src/agent/`. The region is every line before the file's
//! `#[cfg(test)]` items, with comments stripped — so a test module may name the IPC
//! layer freely (three of them do, and the walk-fidelity test below counts them) while
//! production may not.
//!
//! **NOT claimed:** that the dependency direction is architecturally enforced by the
//! compiler. It is not — `commands` and `agent` are siblings in one crate and `agent`
//! could name `commands` tomorrow. This is a CENSUS, the same instrument
//! `tests/childproc_census.rs` is: the rule is a policy the repo has chosen and the
//! guard is what makes breaking it loud. It is also not a claim about the reverse edge:
//! `commands/` naming `agent/` is the ORDINARY direction (`commands/settings.rs` calls
//! `crate::agent::host_tools::host_tool_specs()` to build the tool list) and nothing
//! here polices it.
//!
//! # The house shape, and the one place this departs from it
//!
//! `tests/search_provider_vocabulary.rs` established the desktop's source-text house:
//! read the file, strip comments, PARSE rather than grep, and refuse to read nothing.
//! `tests/childproc_census.rs` established the walk and the `#[cfg(test)]` boundary.
//! This file takes both, and departs from `childproc_census` in ONE deliberate way,
//! because that file's boundary is wrong for this tree:
//!
//! `childproc_census::production_boundary` CUTS the file at the first `#[cfg(test)]`
//! line. That is right for `src-tauri/src`'s top level, where a test module is the last
//! thing in a file. It is WRONG here: `agent/` carries `#[cfg(test)]` items in the
//! MIDDLE of production files — `agent/retention.rs:231` attributes
//! `spawn_retention_loop_on_current`, `agent/provider_auth/refresh.rs` attributes two
//! `spawn_loop` helpers, `agent/host_tools/exec/mod.rs:81` attributes the `pub(crate)
//! use search::specstream_search_at;` re-export, and `exec/search.rs:202` attributes the
//! test-only door itself. Cutting at the first such line would read 231 of
//! `retention.rs`'s lines and STOP — a blind walk that reports a clean bill of health,
//! the exact failure the vacuity floors exist to catch. So the boundary here SKIPS THE
//! ITEM the attribute governs and keeps reading, instead of truncating the file.
//!
//! Comments are stripped for a reason that is visible in this very subject: the
//! docblock whose claim this file pins contains the string `crate::commands::` in its
//! own prose. A scan over raw text would report the argument as a violation of itself.

use std::path::{Path, PathBuf};

/// The needle: a naming of the IPC layer. Deliberately WITHOUT the trailing `::`, so a
/// `use crate::commands::settings;` at the top of a file is caught as surely as a fully
/// qualified call — both name the layer, which is the fact the rule is about.
const IPC_LAYER: &str = "crate::commands";

/// How many times the needle appears in `agent/`'s TEST code today, counted rather than
/// remembered. The number is asserted by [`the_walk_is_not_blind_every_live_hit_is_in_a_test_target`],
/// which is the test that makes the ABSENCE assertion above mean something: if a fourth
/// test-side hit lands, that count reddens and the reader is told to look at why the
/// census's premise moved. It is the figure `exec/search.rs`'s docblock quotes as "three
/// in code" — four in text, because that docblock's own prose spells the path.
const TEST_SIDE_HITS: usize = 3;

/// Whether a trimmed line is COMMENT text, which the census ignores. The
/// `childproc_census` predicate, `*` included so block-comment continuation lines drop
/// too, plus the `/* … */` SPAN strip ([`strip_block_comments`]) the vocabulary file
/// carries — Rust has no JSX, but a `/* … */` on a code line would otherwise survive the
/// line predicate and be read as code.
fn is_comment(trimmed: &str) -> bool {
    ["//", "/*", "*", "*/"]
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

/// Drop every comment from a source, one line at a time, keeping the line numbering of
/// what survives (`(1-based line, text)` pairs).
///
/// The vocabulary file's instrument is a `/* … */` SPAN strip, and copying it verbatim
/// here PANICS on this tree — measured: `agent/session/mod.rs` carries
/// "`image/*`" inside a `///` doc line and `agent/provider_auth/mod.rs` carries
/// "`tests/*.rs`", each an unterminated `/*` to a span scanner. The strip below is
/// therefore LINE-ORDERED instead: a whole-line `//` comment is dropped before any
/// block-comment scan can mistake a glob inside it for an opening delimiter, and only
/// the text that is not already a line comment is searched for `/* … */`. Spans still
/// cross lines (the state carries over), and each span becomes one space so a strip can
/// never join two tokens.
///
/// KNOWN LIMIT, stated rather than glossed, and inherited from the house instrument this
/// copies (`childproc_census::is_comment` has the same one, and for the same reason — a
/// scanner with no lexer): a `//` or a `/*` INSIDE a string literal is treated as a
/// comment start, so `let u = "https://x";` loses its tail. That direction can only
/// HIDE a hit on a line whose string contains both the needle and a comment marker —
/// `crate::commands` inside a URL-shaped string literal, which is not a naming of the
/// layer and could not compile as one. The dangerous direction (a false positive on
/// prose) is the one this file had to close, because its own subject is named in prose.
fn strip_comments(source: &str) -> Vec<(usize, String)> {
    const OPEN: &str = "/*";
    const CLOSE: &str = "*/";

    let mut kept: Vec<(usize, String)> = Vec::new();
    let mut inside = false;
    for (idx, raw) in source.lines().enumerate() {
        let mut line = raw.to_string();
        if inside {
            match line.find(CLOSE) {
                Some(at) => {
                    line = line[at + CLOSE.len()..].to_string();
                    inside = false;
                }
                None => continue,
            }
        }
        if is_comment(line.trim()) {
            continue;
        }
        // Collapse every `/* … */` span that opens and closes on this line; an
        // unterminated one enters the `inside` state and the NEXT line finishes it.
        while let Some(at) = line.find(OPEN) {
            let Some(closed) = line[at..].find(CLOSE) else {
                line.truncate(at);
                inside = true;
                break;
            };
            line.replace_range(at..at + closed + CLOSE.len(), " ");
        }
        if !line.trim().is_empty() {
            kept.push((idx + 1, line));
        }
    }
    kept
}

/// The line index the item governed by the `#[cfg(test)]` attribute at `at` ends at
/// (exclusive): the line AFTER the item's closing brace, or after the item's first line
/// The index AFTER the item the `#[cfg(test)]` attribute at `at` governs.
///
/// Why this exists at all — see the module header: `agent/` attributes SINGLE items in
/// the middle of production files, so the region rule has to be "skip this item", not
/// "stop reading". An attribute line is followed by further attributes and blanks
/// (comments are already gone), and those are consumed here so the scan starts on the
/// item itself. From there the item ends either at the `;` that closes a BRACELESS one
/// (`mod tests;`, `pub(crate) use search::specstream_search_at;`) or at the `}` that
/// returns the brace depth to zero — and the signature is scanned, not assumed to sit on
/// one line, because `agent/provider_auth/refresh.rs:445` and `exec/search.rs:202` both
/// attribute a `fn` whose signature wraps.
///
/// A scan that ran off the end of the file without closing returns `lines.len()`, which
/// is the conservative answer: it drops the tail rather than guessing a boundary.
fn skip_item(lines: &[(usize, String)], at: usize) -> usize {
    let mut j = at + 1;
    while j < lines.len() && lines[j].1.trim_start().starts_with('#') {
        j += 1;
    }
    let mut depth = 0i32;
    let mut k = j;
    while k < lines.len() {
        let trimmed = lines[k].1.trim();
        let before = depth;
        depth += trimmed.matches('{').count() as i32;
        depth -= trimmed.matches('}').count() as i32;
        if before > 0 && depth <= 0 {
            // The `}` that returns a braced item to zero is the item's last line.
            return k + 1;
        }
        if depth == 0 && trimmed.ends_with(';') {
            // The `;` that closes a braceless item (`mod tests;`, a `use`).
            return k + 1;
        }
        k += 1;
    }
    lines.len()
}

/// The production region of one comment-stripped file: every line that is not inside an
/// item a `#[cfg(test)]` attribute governs, each keeping its ORIGINAL 1-based line
/// number so a violation reads as `file:line`.
///
/// Split out from [`production_region`] so the planted-code test can drive it with
/// synthetic text and no I/O — the `childproc_census` shape, and the reason it is worth
/// copying: the needle-integrity assertion then exercises the SAME function the guard
/// uses, not a description of it.
fn production_region_lines(stripped: &[(usize, String)]) -> Vec<(usize, String)> {
    let mut region: Vec<(usize, String)> = Vec::new();
    let mut i = 0;
    while i < stripped.len() {
        if stripped[i].1.trim().starts_with("#[cfg(test)]") {
            i = skip_item(stripped, i);
            continue;
        }
        region.push(stripped[i].clone());
        i += 1;
    }
    region
}

/// `src-tauri/` — anchored on `CARGO_MANIFEST_DIR`, never a level-counting `.parent()`
/// (the crate's own census learned this when the crate left the workspace).
fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The scope: `src-tauri/src/agent` — the module whose legality argument this file pins.
fn agent_root() -> PathBuf {
    manifest_dir().join("src/agent")
}

/// Every `*.rs` under `dir`, recursively, sorted so a violation report is reproducible.
/// Hand-rolled `read_dir` for the same reason `childproc_census` hand-rolls it: a test
/// does not get to add a dependency. Symlinks are not followed, so a link cycle cannot
/// hang the walk.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("the census cannot read {dir:?}: {e}"));
    for entry in entries {
        let entry =
            entry.unwrap_or_else(|e| panic!("the census cannot read an entry of {dir:?}: {e}"));
        let path = entry.path();
        let file_type = entry
            .file_type()
            .unwrap_or_else(|e| panic!("the census cannot stat {}: {e}", path.display()));
        if file_type.is_dir() {
            rust_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

/// The house exclusion: `**/tests.rs` and anything under a `tests/` directory is a test
/// target, not production. This is what makes the three live hits in
/// `agent/session/tests/mod.rs` and `agent/host_tools/tests/{verbs,search}.rs` legal
/// rather than violations — and [`the_walk_is_not_blind_every_live_hit_is_in_a_test_target`]
/// proves the exclusion is the thing excluding them, not a walk that reads nothing.
fn is_test_target(path: &Path) -> bool {
    let norm = path.to_string_lossy().replace('\\', "/");
    norm.ends_with("/tests.rs") || norm == "tests.rs" || norm.contains("/tests/")
}

/// One file's production region, comments and `#[cfg(test)]` items already gone. Panics
/// on an unreadable file rather than skipping it: a census that quietly stops at the
/// first odd file passes for the wrong reason.
fn production_region(path: &Path) -> Vec<(usize, String)> {
    if is_test_target(path) {
        return Vec::new();
    }
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("the census cannot read {}: {e}", path.display()));
    production_region_lines(&strip_comments(&text))
}

/// The whole corpus: every `*.rs` under `src-tauri/src/agent`, as
/// `(path, production region)` pairs sorted by path.
fn scan_agent() -> Vec<(PathBuf, Vec<(usize, String)>)> {
    let mut paths = Vec::new();
    rust_files(&agent_root(), &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|path| (path.clone(), production_region(&path)))
        .collect()
}

/// `file:line` for every production-region line naming the IPC layer.
fn offenders(regions: &[(PathBuf, Vec<(usize, String)>)]) -> Vec<String> {
    let mut hits = Vec::new();
    for (path, region) in regions {
        for (line, _) in region.iter().filter(|(_, t)| t.contains(IPC_LAYER)) {
            hits.push(format!("{}:{line}", path.display()));
        }
    }
    hits
}

/// The failure text, built by ONE function so the planted-code test asserts on the
/// message the guard ACTUALLY prints. It names the consequence and the fix, because the
/// reader will not have the layering argument in their head — they will have a red.
fn violation_message(found: &[String]) -> String {
    format!(
        "Invariant (the `agent/ → commands/` edge): `agent/` PRODUCTION code names the \
         IPC layer at {found:?}. That is the edge the layering forbids, and it is what \
         makes `SPECSTREAM_PROVIDER_ID`'s home legal: `exec/search.rs` declares the \
         const and `commands/search_providers.rs` ALIASES it, which is only legal \
         because the verb cannot name `commands::` and therefore cannot be the one \
         deciding the spelling. Break the edge and that argument is false while \
         everything still compiles. Either move the const (or the need for it) so the \
         edge is not needed, or rewrite the argument in `exec/search.rs`'s docblock on \
         the const and in this file's header — and then this census is the thing that \
         has to change shape, not the code."
    )
}

#[test]
fn agent_production_code_never_names_the_ipc_layer() {
    let corpus = scan_agent();

    // ── VACUITY FLOORS FIRST. Measured at this commit: 24 production `.rs` files
    // under `src/agent` (33 including test targets) and ~5,650 production code lines.
    // Both floors sit well below that, so adding a file can never redden them, and a
    // walk that resolves somewhere else, stops descending, or truncates every file at
    // a mid-file `#[cfg(test)]` reads ~nothing and would otherwise certify an empty
    // corpus as clean. Every ABSENCE invariant is true of nothing on a blind scan.
    let walked = corpus.iter().filter(|(_, r)| !r.is_empty()).count();
    let read_lines: usize = corpus.iter().map(|(_, r)| r.len()).sum();
    assert!(
        walked >= 20,
        "the layering census kept a production region for only {walked} `.rs` files \
         under {:?} — VACUOUS (24 at this commit). A guard that reads nothing reports \
         a clean bill of health for an empty corpus; check the CARGO_MANIFEST_DIR \
         anchor and the `tests/` exclusion.",
        agent_root()
    );
    assert!(
        read_lines >= 4000,
        "the layering census kept only {read_lines} production code lines across \
         {walked} files — VACUOUS (~5650 at this commit). Either the walk is shallow \
         or `skip_item` is swallowing production code: a `#[cfg(test)]` whose brace \
         counting runs off the end of its item truncates the rest of the file, and \
         that is a blind walk wearing a full one.",
    );

    // ── THE EYESIGHT WITNESS. The floors above prove the walk read LINES; they do
    // not prove the scanner could see a naming of the IPC layer if one were there.
    // `childproc_census` makes the same distinction and for the same reason: an
    // absence rule needs a positive arm, or it is decoration.
    let offenders_list = offenders(&corpus);
    assert!(
        offenders_list.is_empty(),
        "{}",
        violation_message(&offenders_list)
    );
}

#[test]
fn the_needle_fires_on_planted_code_and_stays_quiet_on_the_two_shapes_it_must_ignore() {
    // ── PLANTED CODE, driven through the SAME function the guard uses. Four lines,
    // each a shape the census must classify differently:
    //   1. a violation in production — MUST be found AND reported (this is the arm
    //      that makes the absence assertion above capable of going red);
    //   2. the same needle in a doc comment — must be IGNORED (the docblock on the
    //      const in `exec/search.rs` names `crate::commands::` in its own prose, so a
    //      scanner that read prose would report the argument as a violation of
    //      itself, permanently);
    //   3. the same needle inside a `#[cfg(test)]` module — must be IGNORED;
    //   4. production code AFTER that module — must be KEPT, which is the `agent/`
    //      departure from `childproc_census`: four files here carry a `#[cfg(test)]`
    //      item in the middle, and a boundary that truncated at it would go blind on
    //      everything below.
    let planted = "use crate::commands::settings as leaked;\n\
        /// The legality argument names `crate::commands::` in its own prose.\n\
        #[cfg(test)]\n\
        mod tests {\n\
            fn t() { let _ = crate::commands::settings::list_tools(); }\n\
        }\n\
        fn after_the_test_module() {}";
    let region = production_region_lines(&strip_comments(planted));
    let kept: Vec<&str> = region.iter().map(|(_, t)| t.as_str()).collect();

    assert_eq!(
        kept,
        vec![
            "use crate::commands::settings as leaked;",
            "fn after_the_test_module() {}",
        ],
        "the region must keep production code (before AND after the `#[cfg(test)]` \
         module), drop the doc line, and drop the whole attributed module; got {kept:?}"
    );

    // And the needle genuinely fires on what survived, through the guard's own
    // collector — the line number included, because a red that cannot point is a red
    // that sends the reader hunting.
    let violations = offenders(&[(PathBuf::from("planted.rs"), region)]);
    assert_eq!(
        violations,
        vec!["planted.rs:1".to_string()],
        "the collector must report exactly the planted violation, at its line, and \
         must NOT report the doc-comment or the `#[cfg(test)]` occurrence — if it \
         reports nothing, the guard above can never go red."
    );
}

/// Every CODE line of a file: block comments stripped, whole-line comments dropped,
/// `#[cfg(test)]` regions LEFT IN. This is "in code" as `exec/search.rs`'s docblock
/// means it — the figure that file quotes as "three in code" while the same path
/// appears a FOURTH time in that docblock's own prose. The guard's own view
/// ([`production_region`]) is narrower again: code lines minus the test regions.
fn code_lines(text: &str) -> Vec<(usize, String)> {
    strip_comments(text)
}

#[test]
fn the_walk_is_not_blind_every_live_hit_is_in_a_test_target() {
    // ── POSITIVE CONTROL ON THE REAL TREE, and the arm that pins the number the
    // docblock quotes. The whole-file CODE view of `src/agent` — comments out, test
    // regions LEFT IN — DOES find the needle: three times, every one inside a test
    // target. So:
    //
    //   * the path anchor is right (the walk resolves into `src/agent` and reads it);
    //   * the needle is the real spelling (it occurs in this tree, today);
    //   * the ABSENCE the guard asserts is produced by the `#[cfg(test)]` / `tests/`
    //     exclusion doing its job, not by a scan that saw nothing.
    //
    // The count is asserted too, and that is deliberate: `exec/search.rs`'s docblock
    // says "three in code" — four in TEXT, because that docblock's own prose spells
    // the path, which is exactly why both views here read comments out. A fourth
    // test-side hit is not itself a violation — but it means the sentence quoted in
    // the docblock moved, and this is the only place the figure is measured, so it
    // reddens here rather than rotting there.
    let mut paths = Vec::new();
    rust_files(&agent_root(), &mut paths);
    paths.sort();
    assert!(
        paths.len() >= 30,
        "the fidelity check found only {} `.rs` files under {:?} — VACUOUS (33 at this \
         commit, 24 of them production)",
        paths.len(),
        agent_root()
    );

    let mut live: Vec<String> = Vec::new();
    for path in &paths {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
        // Comments OUT, test regions IN — the "in code" the docblock's figure means.
        // (`exec/search.rs` names the path a fourth time, inside its own doc comment,
        // and a scan that counted prose would report four.)
        for (idx, line) in code_lines(&text) {
            if line.contains(IPC_LAYER) {
                live.push(format!("{}:{}", path.display(), idx));
            }
        }
    }

    assert_eq!(
        live.len(),
        TEST_SIDE_HITS,
        "the needle `{IPC_LAYER}` occurs {} times in `src/agent`'s text, not {TEST_SIDE_HITS}; \
         measured {live:?}. If a test-side hit was added or removed, the figure \
         `exec/search.rs`'s docblock quotes moved with it — update the docblock and \
         `TEST_SIDE_HITS` together, or the sentence is decoration again.",
        live.len()
    );
    for hit in &live {
        let path = Path::new(hit.rsplit_once(':').expect("file:line").0);
        assert!(
            is_test_target(path),
            "the needle occurs in PRODUCTION text at {hit}, which the guard above must \
             have reported — if it did not, the guard and this control disagree, and the \
             disagreement is the bug (a region rule that hides a real hit is worse than \
             no rule at all)."
        );
    }
}
