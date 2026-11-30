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
//! `*.rs` under `src-tauri/src/agent/`. The region is every line EXCEPT those an
//! `#[cfg(test)]` item governs, with comments stripped — so a test module may name the
//! IPC layer freely (three of them do, and the walk-fidelity test below counts them)
//! while production may not.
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
//! MIDDLE of production files — `retention.rs` attributes
//! `spawn_retention_loop_on_current`, `provider_auth/refresh.rs` attributes the two
//! `spawn_loop` helpers, `host_tools/exec/mod.rs` attributes the `pub(crate)
//! use search::specstream_search_at;` re-export, `host_tools/mod.rs` attributes its
//! `mod tests;`, and `exec/search.rs`'s `specstream_search_at` — its `#[cfg(test)]`
//! attribute sits above a signature that wraps — is the test-only door itself. Five
//! files, measured. Cutting at the first such line would read fewer than half of
//! `retention.rs`'s production lines and STOP — a blind walk that reports a clean bill
//! of health, the exact failure the vacuity floors exist to catch. So the boundary here
//! SKIPS THE ITEM the attribute governs and keeps reading, instead of truncating the
//! file.
//!
//! # Skipping an item is a brace count, and a brace count can go blind
//!
//! Skipping is only safe if the scan finds the item's real end, and it counts braces to
//! do it. Two ways that fails, and BOTH are refusals rather than fallbacks, because for
//! an ABSENCE invariant a region that quietly stops short is indistinguishable from a
//! region that read everything:
//!
//!   * the scan reaches the end of the file still open — the item never closed, so
//!     everything below it would be certified clean unread. [`skip_item`] refuses.
//!   * the scan stays open past its own item and steps OVER the next `#[cfg(test)]`,
//!     swallowing it and any production line mis-attributed to it. The loop counts the
//!     attributes it consumed against those present and refuses on a mismatch.
//!
//! [`an_unterminated_cfg_test_item_errors_rather_than_certifying_the_tail_clean`] plants
//! both the failure and its control, so neither refusal is an unproven claim. The
//! vacuity floor is NOT the answer here: 4,000 against a measured 5,108 leaves a fifth
//! of slack, so one truncated file stays green. The mechanism is reachable, not
//! theoretical — a brace inside a literal is invisible to a line scanner, and `agent/`
//! ships them (`errors.rs` parses `"{"` as a JSON test input, `refresh.rs` and
//! `exec/search.rs` carry JSON bodies), which is why [`brace_delta`] blanks string
//! interiors before counting and why its own remaining limits are stated there rather
//! than assumed away.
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
/// in code" — FIVE in text, because that same docblock's own prose spells the path twice
/// more (once to state the rule, once to state that this census enforces it).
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

/// The brace DEPTH one line contributes, with the inside of every `"…"` span blanked.
///
/// This exists because the census's boundary is a BRACE COUNT and a brace count has to
/// know what a brace is. `agent/` is full of braces that are not code — `errors.rs`
/// parses `"{"` as a JSON test input, a lone `{` inside a string literal, and
/// `refresh.rs` / `exec/search.rs` carry JSON bodies — and a counter that reads such a
/// brace as code never returns to depth zero. That is not hypothetical: MEASURED at this
/// commit, the naive count loses sync with `errors.rs` at exactly that `"{` and reports
/// the file's final `mod tests` as RUNNING OFF THE END, which [`skip_item`] would then
/// refuse — a FALSE alarm on a healthy file. Blanking string interiors is what makes the
/// loud arm affordable rather than a false alarm, and it changes no other boundary: the
/// production region is byte-identical either way.
///
/// TWO STATED LIMITS, both inherited from having no lexer:
///   * `'{'` — a brace in a CHAR literal — is still counted, because telling `'` from
///     a quote starts needs more state than this line-scanner carries. No production
///     file under `agent/` has one today (measured: zero), and
///     [`an_unterminated_cfg_test_item_errors_rather_than_certifying_the_tail_clean`]
///     plants one deliberately, to keep that limit provably reachable rather than
///     merely asserted away.
///   * a raw string `r#"{"a":1}"#` is counted as code, because its delimiters are not
///     `"`-balanced. Measured against the live tree: `agent/` does contain raw strings
///     with braces (`exec/search.rs`, `harness/store.rs`, `refresh.rs`) and blanking
///     them changes EVERY skip boundary by nothing — all 17 `#[cfg(test)]` attributes
///     across the 24 production files resolve to the same closing line either way, and
///     the production region is byte-identical. So this imprecision is currently
///     provably harmless, and it is stated because an unlisted inaccuracy in a metric
///     becomes an argument later.
fn brace_delta(trimmed: &str) -> i32 {
    let mut counted = String::with_capacity(trimmed.len());
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            counted.push(c);
            continue;
        }
        // Inside `"…"`: drop everything, honouring `\` escapes, up to the closing `"`.
        // An unterminated span (a multi-line literal's continuation) simply runs to the
        // end of THIS line — the state is deliberately not carried across lines, which
        // is what keeps this a line scanner; measured, carrying it changes no boundary.
        counted.push(' ');
        while let Some(inner) = chars.next() {
            if inner == '\\' {
                chars.next();
                continue;
            }
            if inner == '"' {
                break;
            }
        }
    }
    counted.matches('{').count() as i32 - counted.matches('}').count() as i32
}

/// The index AFTER the item the `#[cfg(test)]` attribute at `at` governs.
///
/// Why this exists at all — see the module header: `agent/` attributes SINGLE items in
/// the middle of production files, so the region rule has to be "skip this item", not
/// "stop reading". An attribute line is followed by further attributes and blanks
/// (comments are already gone), and those are consumed here so the scan starts on the
/// item itself. From there the item ends either at the `;` that closes a BRACELESS one
/// (`mod tests;`, `pub(crate) use search::specstream_search_at;`) or at the `}` that
/// returns the brace depth to zero — and the signature is scanned, not assumed to sit on
/// one line, because `refresh.rs`'s `spawn_loop` and `exec/search.rs`'s
/// `specstream_search_at` both attribute a `fn` whose signature wraps.
///
/// A scan that reaches the end of the file without closing PANICS, naming the source and
/// its attribute line. It used to return `lines.len()`, which this docblock called "the
/// conservative answer: it drops the tail rather than guessing a boundary" — and that
/// word was wrong. For an ABSENCE invariant, dropping the tail is the BLIND answer: the
/// region stops short and everything below the runaway is certified clean unread, which
/// is the one failure mode a guard like this must never be able to produce. `source` is
/// threaded in for exactly that message — a refusal that cannot name its file is a
/// refusal the reader has to go hunting for.
fn skip_item(lines: &[(usize, String)], at: usize, source: &Path) -> usize {
    let mut j = at + 1;
    while j < lines.len() && lines[j].1.trim_start().starts_with('#') {
        j += 1;
    }
    let mut depth = 0i32;
    let mut k = j;
    while k < lines.len() {
        let trimmed = lines[k].1.trim();
        let before = depth;
        depth += brace_delta(trimmed);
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
    let attributed = lines[at].0;
    let where_seen = source.display();
    panic!(
        "Invariant (the layering census must not go blind): `{where_seen}:{attributed}` \
         carries a `#[cfg(test)]` item that NEVER CLOSES — the brace scan reached the \
         end of the file ({file_lines} kept line(s)) still at depth {depth}, so the \
         item's extent is unknown and every line below it would be certified clean \
         WITHOUT BEING READ. For an absence rule that is the blind answer, not a safe \
         one, so this is a refusal. Either the item's braces really are unbalanced \
         (fix the file), or the scanner lost sync with it: `{attributed}` opens an item \
         whose body holds a brace this line-scanner cannot see through — a brace in a \
         `'…'` char literal, or in a raw string, both stated limits of \
         [`brace_delta`] — and then the fix belongs in `brace_delta`, which must learn \
         the shape rather than stop reading.",
        file_lines = lines.len(),
    )
}

/// The production region of one comment-stripped file: every line that is not inside an
/// item a `#[cfg(test)]` attribute governs, each keeping its ORIGINAL 1-based line
/// number so a violation reads as `file:line`.
///
/// Split out from [`production_region`] so the planted-code test can drive it with
/// synthetic text and no I/O — the `childproc_census` shape, and the reason it is worth
/// copying: the needle-integrity assertion then exercises the SAME function the guard
/// uses, not a description of it. `source` is carried only so [`skip_item`]'s runaway
/// refusal can name the file it was reading; the planted tests pass a synthetic name and
/// the live guard passes the real path, which is what makes those tests refuse the way
/// the guard would.
///
/// THE SWALLOW ARM. [`skip_item`]'s refusal catches an item that runs off the END, but a
/// scan that stays open LONGER than the item really is (a brace inside a string or a
/// char literal holds the depth above zero) can step clean over the NEXT `#[cfg(test)]`
/// and swallow it — that item's body, and any production line the scan mis-attributed to
/// it, silently leave the region. Nothing else notices, because a missing line looks like
/// a clean line. So the loop counts the attributes it actually CONSUMED and compares
/// against the ones PRESENT: two counts of one fact, where the second is reachable only
/// by visiting an index, so a jump that lands past an attribute is a mismatch.
fn production_region_lines(stripped: &[(usize, String)], source: &Path) -> Vec<(usize, String)> {
    let mut region: Vec<(usize, String)> = Vec::new();
    let mut consumed = 0;
    let mut i = 0;
    while i < stripped.len() {
        if stripped[i].1.trim().starts_with("#[cfg(test)]") {
            consumed += 1;
            let next = skip_item(stripped, i, source);
            assert!(
                next > i,
                "Invariant (the layering census must not go blind): `skip_item` made no \
                 progress past the `#[cfg(test)]` at {source:?} (index {i} -> {next}), \
                 so the region loop would spin on it forever. A boundary that cannot \
                 advance is not a boundary.",
            );
            i = next;
            continue;
        }
        region.push(stripped[i].clone());
        i += 1;
    }
    let present = stripped
        .iter()
        .filter(|(_, t)| t.trim().starts_with("#[cfg(test)]"))
        .count();
    assert!(
        consumed == present,
        "Invariant (the layering census must not go blind): `{}` holds {present} \
         `#[cfg(test)]` attributes in its comment-stripped text but the region loop \
         reached only {consumed} — a `skip_item` scan stayed open past its own item (a \
         brace inside a literal holds the depth above zero) and stepped OVER the next \
         one, so that item and everything the scan mis-attributed to it dropped out of \
         the production region unseen. A line that is missing reads exactly like a line \
         that is clean, so this is a refusal and not a skip.",
        source.display(),
    );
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
/// first odd file passes for the wrong reason. The two blindness refusals — a `#[cfg(test)]`
/// item that never closes, and a scan that swallows the next one — live in
/// [`production_region_lines`], which the planted tests drive directly.
fn production_region(path: &Path) -> Vec<(usize, String)> {
    if is_test_target(path) {
        return Vec::new();
    }
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("the census cannot read {}: {e}", path.display()));
    production_region_lines(&strip_comments(&text), path)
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
    // under `src/agent` (33 including test targets) and 5,108 production code lines.
    // Both floors sit well below that, so adding a file can never redden them, and a
    // walk that resolves somewhere else, stops descending, or truncates every file at
    // a mid-file `#[cfg(test)]` reads ~nothing and would otherwise certify an empty
    // corpus as clean. Every ABSENCE invariant is true of nothing on a blind scan.
    //
    // WHAT THESE FLOORS DO NOT CATCH, stated because the margin is real: 4,000 against
    // a measured 5,108 is roughly a fifth of slack, so ONE file truncated by a runaway
    // `#[cfg(test)]` item stays comfortably above the floor. The floor is a blackout
    // detector, not a truncation detector — catching a runaway is the job of the two
    // refusals in [`production_region_lines`] (an item that never closes, and a scan
    // that swallows the next attribute), and those are what
    // [`an_unterminated_cfg_test_item_errors_rather_than_certifying_the_tail_clean`]
    // proves have teeth. Do not read this floor as the answer to that failure mode.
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
         {walked} files — VACUOUS (5,108 at this commit). Either the walk is shallow \
         or every file is being truncated at once; a single file lost to a runaway \
         `#[cfg(test)]` item is caught by the refusals in `production_region_lines`, \
         not here, and this floor only sees a walk that read almost nothing.",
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
    //      departure from `childproc_census`: five files here carry a `#[cfg(test)]`
    //      item in the middle, and a boundary that truncated at it would go blind on
    //      everything below.
    let planted = "use crate::commands::settings as leaked;\n\
        /// The legality argument names `crate::commands::` in its own prose.\n\
        #[cfg(test)]\n\
        mod tests {\n\
            fn t() { let _ = crate::commands::settings::list_tools(); }\n\
        }\n\
        fn after_the_test_module() {}";
    let region = production_region_lines(&strip_comments(planted), Path::new("planted.rs"));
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
/// appears TWICE more in that file's prose (five in text all told). The guard's own
/// view ([`production_region`]) is narrower again: code lines minus the test regions.
fn code_lines(text: &str) -> Vec<(usize, String)> {
    strip_comments(text)
}

/// The fixture both halves of the runaway test below share: one production line, one
/// `#[cfg(test)]` item, and ONE production violation BELOW that item. The only thing
/// that differs between the two fixtures is whether the item's braces balance — so
/// whatever the two halves conclude, they conclude it about the boundary and not about
/// the needle.
///
/// The body is the pivot: `BODY_UNBALANCED` holds a `'{'` char literal, which no line
/// scanner can tell from code, and `BODY_BALANCED` holds the same shape with the brace
/// removed.
const RUNAWAY_HEAD: &str = "fn production_above_the_runaway() {}\n\
    #[cfg(test)]\n\
    mod tests {\n";
const RUNAWAY_TAIL: &str = "    }\n\
    }\n\
    fn production_below_the_runaway() { let _ = crate::commands::settings::list_tools(); }";
/// The unbalanced body: a `{` inside a char literal, which the census counts as code
/// because a scanner with no lexer cannot see through `'…'` (the same known limit
/// [`strip_comments`] states for `//` and `/*` inside a string). Depth never returns to
/// zero, so the item never closes and the violation below is never reached.
const BODY_UNBALANCED: &str = "    fn a_char_literal_the_scanner_cannot_see_through() {\n\
    let _open_brace = '{';\n";
/// The same body with the brace gone, so the item closes where it should.
const BODY_BALANCED: &str = "    fn a_balanced_body() {\n\
    let _count = 1;\n";

/// THE RUNAWAY ARM. An unterminated `#[cfg(test)]` item used to return `lines.len()`,
/// which its own docblock called "the conservative answer". For an ABSENCE invariant
/// that is exactly backwards: certifying every line below the runaway as clean is the
/// BLIND answer, and it is the one answer that makes this whole file worthless — an
/// absence guard that stops reading prints the same green as an absence guard that read
/// everything. This test is the proof that the guard now ERRORS instead.
///
/// Both halves run, and the pair is what makes the first half meaningful: without the
/// second, the panic could be the fixture being unreadable rather than the runaway
/// being caught.
#[test]
fn an_unterminated_cfg_test_item_errors_rather_than_certifying_the_tail_clean() {
    // ── HALF ONE: the runaway REFUSES. Same fixture, same violation below, one `{`
    // in a char literal making the item unterminated.
    let runaway = format!("{RUNAWAY_HEAD}{BODY_UNBALANCED}{RUNAWAY_TAIL}");
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        production_region_lines(&strip_comments(&runaway), Path::new("runaway.rs"))
    }));
    let panic = match outcome {
        Ok(region) => panic!(
            "the runaway CAME BACK AS A CLEAN BILL OF HEALTH — the region kept {} \
             line(s) {:#?} and reported no violation, so everything below the \
             unterminated `#[cfg(test)]` item was certified clean without being read. \
             That is the blind answer, and it is what this test exists to refuse.",
            region.len(),
            region
                .iter()
                .map(|(n, t)| format!("{n}:{t}"))
                .collect::<Vec<_>>(),
        ),
        Err(panic) => panic,
    };
    // And the refusal NAMES its subject — a red that cannot say which item and which
    // line is a red the reader has to go hunting for.
    let message = panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
        .expect("the runaway refusal panics with a message");
    assert!(
        message.contains("runaway.rs") && message.contains(":2"),
        "the refusal must name the source and the line its `#[cfg(test)]` attribute \
         sits on, so the reader can go straight to it; got {message:?}"
    );
    assert!(
        message.contains("NEVER CLOSES"),
        "the refusal must say what happened to the item, not just that something \
         failed; got {message:?}"
    );

    // ── HALF TWO: the CONTROL. Identical fixture, brace removed, so the item closes.
    // Now the region reaches PAST the item and the guard's own collector reports the
    // violation below it — which proves the needle, the exclusion and the fixture are
    // all sound, and that half one's refusal is about the runaway and nothing else.
    let closed = format!("{RUNAWAY_HEAD}{BODY_BALANCED}{RUNAWAY_TAIL}");
    let region = production_region_lines(&strip_comments(&closed), Path::new("control.rs"));
    assert_eq!(
        offenders(&[(PathBuf::from("control.rs"), region.clone())]),
        vec!["control.rs:8".to_string()],
        "with the item closed, the production line BELOW it must be read and its \
         violation reported — if this reports nothing, half one proves nothing about \
         the runaway and only that the scanner cannot see the needle at all; kept \
         {region:#?}",
    );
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
    // says "three in code" — FIVE in TEXT, because that docblock's own prose spells the
    // path twice more (once to state the rule, once to say this census pins it), which
    // is exactly why both views here read comments out. A fourth test-side hit is not
    // itself a violation — but it means the sentence quoted in the docblock moved, and
    // this is the only place the figure is measured, so it reddens here rather than
    // rotting there.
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
        // (`exec/search.rs` spells the path twice more inside its own doc comment, and
        // a scan that counted prose would report five.)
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
