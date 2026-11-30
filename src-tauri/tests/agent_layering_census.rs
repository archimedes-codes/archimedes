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
//! files, measured: 13 of the 24 production files carry a `#[cfg(test)]` attribute at all
//! (17 attributes in total), and exactly these five have PRODUCTION lines below the first
//! one, so exactly these five are where a truncating boundary goes blind. Cutting at the
//! first such line would keep 95 of `retention.rs`'s 203 production lines — fewer than
//! half — and STOP there, a blind walk that reports a clean bill of health, the exact
//! failure the vacuity floors exist to catch. So the boundary here SKIPS THE ITEM the
//! attribute governs and keeps reading, instead of truncating the file.
//!
//! # Skipping an item is a brace count, and a brace count can go blind
//!
//! Skipping is only safe if the scan finds the item's real end, and it counts braces to
//! do it. FIVE ways that fail, and ALL FIVE are refusals rather than fallbacks,
//! because for an ABSENCE invariant a region that quietly stops short is
//! indistinguishable from a region that read everything:
//!
//!   * **runaway** — the scan reaches the end of the file still open, so the item never
//!     closed and everything below it would be certified clean unread. [`skip_item`]
//!     refuses.
//!   * **swallow** — the scan stays open past its own item and steps OVER the next
//!     `#[cfg(test)]`, swallowing it and any production line mis-attributed to it. The
//!     loop counts the attributes it consumed against those present and refuses on a
//!     mismatch.
//!   * **depth** — the walk meets a `#[cfg(test)]` at a brace depth other than zero, which
//!     means it is standing inside an item it believes it finished. The reconciliation
//!     above cannot see this (a jump can land ON an attribute rather than PAST one), so
//!     [`production_region_lines`] asserts the depth directly — which makes a jump over an
//!     attribute STRUCTURALLY impossible rather than merely unlikely, since an attribute at
//!     depth 0 is the only shape a correct walk can meet.
//!   * **closer** — the scan comes back to depth zero below the item's real end, because a
//!     `'}'` char literal several lines further down pulls it there, so the line it stops on
//!     is NOT that item's closer and everything between the real end and that line leaves
//!     the region silently. The assertion is on the boundary rather than on a count: the
//!     line a brace-closed item stops on must hold nothing but its closer
//!     ([`only_a_closer`]).
//!   * **self-contained item on the attribute's own item line** — `mod a { fn t() {} }`.
//!     That line is brace-NEUTRAL while HOLDING a `{`, so the scan leaves it at the depth
//!     it entered it at and NOTHING below can bound the item: no closer is ever crossed at
//!     a depth above zero (arm 4), the file does not end with the depth still up (arm 1),
//!     the walk's depth stays 0 (arm 3) and every attribute is still visited (arm 2).
//!     Measured before this arm existed, the fixture kept 0 lines and reported 0 violations
//!     with every one of the four arms satisfied. [`skip_item`] refuses.
//!
//! # What the five arms do NOT close, and what the fifth one cost
//!
//! This header has overclaimed before, so the limit goes in its own section rather than
//! in a clause.
//!
//! THE LIMIT THIS FILE USED TO PUBLISH IS FALSE, and here it is in its own words: it
//! claimed that `#[cfg(test)]` over `mod a { fn t() { let _o = '{'; } }`, followed by
//! `fn later() { let _c = '}'; let _ = crate::commands::x(); }`, "keeps ONE line and
//! reports nothing", and that nothing short of a real parser closed it. Re-run through the
//! real functions, that fixture is REFUSED — by the closer arm, on the message "was skipped
//! as ending on line 3 … owns more than the item's closer", because the line it stopped on
//! is a whole function and not a boundary. The paragraph was pessimistic in the wrong
//! direction, and a limit nobody can reproduce is worth no more than the overclaim on the
//! other side of it, so it is gone.
//!
//! WHAT SURVIVES is the CLASS that example was reaching for, in the one layout the closer
//! arm has no purchase on: a desync that lands EXACTLY on a line which IS a lone closer.
//! `#[cfg(test)]` / `mod a {` / `fn t() { let _o = '{'; }` / `}`, then `fn prod_one() {` /
//! `let _ = crate::commands::x();` / `}`, then `fn later() {` / `let _c = '}';` / `}`. The
//! char literal holds the count above zero through `prod_one`, and `later()`'s final `}`
//! brings it back to zero — a line that satisfies [`only_a_closer`], an attribute met at
//! depth 0, a file that balances overall, and a region that keeps 0 lines and reports 0
//! violations. Measured against the real `production_region_lines`: refused by nothing. No
//! count of lines, attributes or depths taken over a file separates that region from a
//! correct one, so this needs a real parser — or [`brace_delta`] learning the `'…'` shape,
//! which is what every refusal message in this file points at. It is ONE limit and it is
//! the char-literal limit restated as a walk failure, not a sixth blind spot: it needs a
//! brace a line scanner cannot see through, and `agent/` has none (measured, below).
//!
//! ARM FIVE'S OWN COST runs the other way and is worth naming, since it is a refusal
//! rather than support: the shape it refuses is legal Rust, so a file that writes
//! `#[cfg(test)]` over a one-line `mod a { fn t() {} }` now gets a RED instead of a
//! boundary. That is the cheaper error by a wide margin — a red on a healthy file sends
//! someone to a line, while the `j + 1` this arm declines to return would have made the
//! guard CERTIFIED an extent it never verified and handed them a green. Splitting the item
//! across lines, or dropping its braces as the four `mod tests;` / `pub(crate) use …;`
//! items do, is the fix — and every one of the 17 live items already takes one of those
//! two shapes.
//!
//! Every arm is planted with its own control, so NO refusal in this file is an unproven
//! claim: [`an_unterminated_cfg_test_item_errors_rather_than_certifying_the_tail_clean`]
//! the runaway arm,
//! [`a_cfg_test_item_that_swallows_the_next_attribute_is_refused_not_skipped`] the swallow
//! arm, [`an_attribute_the_walk_meets_inside_an_item_is_refused`] the depth arm,
//! [`an_item_that_ends_on_a_line_owning_more_than_its_closer_is_refused`] the closer arm,
//! and [`a_self_contained_braced_item_on_the_attribute_line_is_refused`] the fifth.
//! That each test asserts WHICH message fired is deliberate: the arms are neighbours and
//! a fixture that reddens the wrong one proves nothing — which is why each one also asserts
//! the OTHER arms' markers are ABSENT. The vacuity floor is NOT the answer here: 4,000
//! against a measured 5,108 leaves a fifth of slack, so one truncated file stays green. The
//! mechanism is reachable in principle, not theoretical — a brace inside a literal is
//! invisible to a line scanner — which is why [`brace_delta`] blanks string interiors before
//! counting and why its own remaining limits are stated there rather than assumed away.
//!
//! STATED PLAINLY, because the arms above read like an incident report and are not: NONE
//! of these shapes is reachable in `agent/` TODAY. Measured — no `'{'` or
//! `'}'` char literal in any production file (the three `'{0}'` sequences in `errors.rs`
//! sit inside `#[error("…")]` STRINGS, whose interiors [`brace_delta`] blanks, so they
//! never reach the count), no raw string with an odd interior quote count (see
//! [`brace_delta`]), and all 17 `#[cfg(test)]` item lines in the 24 production files shaped
//! as opens-brace 10, braceless-`;`-terminated 4, wrapped-signature 3 — ZERO of the
//! self-contained shape arm five refuses, and no such line anywhere in `src-tauri/src/`.
//! Nothing here plugs a live hole; it removes a blind spot, which is the whole job of a
//! guard against a failure that has not happened yet.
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
///     file under `agent/` has one today (measured: zero — the `'{0}'` sequences in
///     `errors.rs` are inside `#[error("…")]` STRINGS, which this function blanks), and
///     [`an_unterminated_cfg_test_item_errors_rather_than_certifying_the_tail_clean`]
///     plants one deliberately, to keep that limit provably reachable rather than
///     merely asserted away.
///   * a raw string is blanked by accident, not by design, and only halfway. The
///     `"`-balanced blanking below does not know about `r#"…"#`, so it treats the raw
///     string's OWN delimiters as a string: `r#"{"a":1}"#` blanks to `r# a #` and
///     `r#"{"data":null}"#` to `r# data #` — delta 0. So a raw string's interior IS
///     blanked whenever its interior quote count is EVEN, which is every live case
///     (measured: 11 brace-carrying raw-string lines across `exec/search.rs`,
///     `harness/store.rs` and `refresh.rs`, every one with an even quote count, every
///     one delta 0). The residual is the case that count does NOT cover: an ODD interior
///     quote count leaves the scan inside the literal when the real string ends, so the
///     tail after the closing `"#` is read as a string and the opening `"#` as one
///     opening — `r#"x"{"#` blanks to `r# { ` and yields delta **+1**, silently. Measured
///     against the live tree: zero such lines, and blanking raw strings properly changes
///     EVERY skip boundary by nothing — all 17 `#[cfg(test)]` attributes across the 24
///     production files resolve to the same closing line either way and the production
///     region is byte-identical (measured: same 5,108 lines, same 17 boundaries). So this
///     imprecision is currently provably harmless — and the odd-count residual is stated
///     because an unlisted inaccuracy in a metric becomes an argument later.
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

/// The index AFTER the item the `#[cfg(test)]` attribute at `at` governs, and whether
/// that item ended at a BRACE returning to depth zero (`true`) or at the `;` of a
/// braceless one (`false`).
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
/// Neither of those two endings can be reached for an item whose FIRST line is
/// brace-NEUTRAL while holding a `{` (`mod a { fn t() {} }`), and that is a third PANIC,
/// not a third answer: the scan leaves such a line at the depth it entered it at, so no
/// later line can be shown to be the item's end and the shape is indistinguishable from a
/// desync that landed on it. See
/// [`a_self_contained_braced_item_on_the_attribute_line_is_refused`].
///
/// A scan that reaches the end of the file without closing PANICS, naming the source and
/// its attribute line. It used to return `lines.len()`, which this docblock called "the
/// conservative answer: it drops the tail rather than guessing a boundary" — and that
/// word was wrong. For an ABSENCE invariant, dropping the tail is the BLIND answer: the
/// region stops short and everything below the runaway is certified clean unread, which
/// is the one failure mode a guard like this must never be able to produce. `source` is
/// threaded in for exactly that message — a refusal that cannot name its file is a
/// refusal the reader has to go hunting for.
fn skip_item(lines: &[(usize, String)], at: usize, source: &Path) -> (usize, bool) {
    let mut j = at + 1;
    while j < lines.len() && lines[j].1.trim_start().starts_with('#') {
        j += 1;
    }
    let mut depth = 0i32;
    let mut k = j;
    // THE SELF-CONTAINED-ITEM ARM, evaluated on the item line before any counting.
    //
    // A line that is BRACE-NEUTRAL while HOLDING a `{` — `mod a { fn t() {} }` — leaves
    // the scan at the depth it started, so no arm below can ever fire: the closer arm
    // needs a closer crossed at a depth that was above zero, the `;` arm needs a line
    // that ends in `;`, the runaway arm needs the file to end with the depth still up,
    // and the walk's own depth and attribute reconciliation see nothing because every
    // attribute is still visited and every line below is simply attributed to this item.
    // The result is a region that drops the item's supposed body AND everything under it,
    // reports nothing, and returns normally.
    //
    // This is a REFUSAL and not support, and the reason is the same one the other arms
    // give: the shape of that line is exactly as consistent with "the item is self-
    // contained here, so the next line is production" as with "this scan arrived here
    // already out of sync with the file", and a line scanner cannot tell those apart.
    // Returning `j + 1` would make the guard confident about an extent it never verified.
    // Even a `;` on such a line proves nothing to a scan that may not be where it thinks
    // it is, which is why this arm is evaluated BEFORE the `;` arm rather than after it.
    if j < lines.len() {
        let item_line = lines[j].1.trim();
        if brace_delta(item_line) == 0 && item_line.contains('{') {
            let attributed = lines[at].0;
            let where_seen = source.display();
            panic!(
                "Invariant (the layering census must not go blind): `{where_seen}:{attributed}` \
                 attributes an item whose FIRST line `{item_line}` is brace-NEUTRAL while \
                 HOLDING a `{{` — a SELF-CONTAINED braced item, one that opens and closes \
                 its braces on the attribute's own item line. `skip_item` starts that line \
                 at depth 0 and leaves it at depth 0, so nothing below can bound the item: \
                 no closer is ever crossed at a depth above zero (the closer arm cannot \
                 fire), the scan is never still open at the end of the file (the runaway \
                 arm cannot fire), the walk's own depth stays 0 and every attribute is \
                 still visited (neither walk arm can fire). The scanner therefore CANNOT \
                 distinguish a self-contained item's extent from a desync that landed on \
                 it, and it refuses rather than CERTIFYING THE TAIL below as clean without \
                 reading it. Either split the item across lines or drop its braces \
                 entirely — every one of the 17 `#[cfg(test)]` items in `agent/` does one \
                 or the other, which is why this arm costs nothing today — or teach the \
                 boundary to parse the item instead of counting its braces.",
            );
        }
    }
    while k < lines.len() {
        let trimmed = lines[k].1.trim();
        let before = depth;
        depth += brace_delta(trimmed);
        if before > 0 && depth <= 0 {
            // The `}` that returns a braced item to zero is the item's last line.
            return (k + 1, true);
        }
        if depth == 0 && trimmed.ends_with(';') {
            // The `;` that closes a braceless item (`mod tests;`, a `use`).
            return (k + 1, false);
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
         `'…'` char literal, or a raw string whose interior quote count is odd, both \
         stated limits of [`brace_delta`] — and then the fix belongs in `brace_delta`, \
         which must learn the shape rather than stop reading.",
        file_lines = lines.len(),
    )
}

/// Whether the line a skipped item stopped on really is that item's closer.
///
/// A BRACE-closed item's last line must hold nothing but closers — `}`, `)`, `]`, which
/// may carry the trailing `;` of a `};`-style item — so `}` and `})` pass and
/// `fn later() { let _close = '}'; }` does not. A BRACELESS item's terminating line is
/// the `;` line [`skip_item`] accepted, so that arm restates the boundary it was built
/// from; the arm with teeth is the braced one, and it is what the CLOSER assertion in
/// [`production_region_lines`] turns on.
///
/// Measured, all 17 skip boundaries in `agent/` pass today — 13 land on a lone `}`, 4 on
/// a `;`-terminated `mod tests;` / `pub(crate) use search::specstream_search_at;` — so
/// the rule costs nothing on a healthy tree and forbids the desync shape the
/// consumed-versus-present reconciliation cannot see (the other one that reconciliation is
/// blind to, a self-contained item on the attribute's item line, is refused earlier, in
/// [`skip_item`] — see [`a_self_contained_braced_item_on_the_attribute_line_is_refused`]).
fn only_a_closer(trimmed: &str, ended_at_brace: bool) -> bool {
    // A braceless item ends at its `;`; a braced one at its closer, which may carry the
    // trailing `;` of a `};`-style item (macro invocation, const initializer).
    let body = trimmed.strip_suffix(';').unwrap_or(trimmed);
    if ended_at_brace {
        return !body.is_empty() && body.chars().all(|c| "})]".contains(c));
    }
    !trimmed.is_empty() && trimmed.ends_with(';')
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
///
/// THE JUMP-INSIDE-AN-ITEM ARM, which the reconciliation above is blind to. A scan can
/// also come back to depth zero LATE and land inside a later production item — a `'}'`
/// char literal below the item pulls the depth down to zero on a line that is not the
/// item's closer — and then every production line between the real end and that line
/// leaves the region while `consumed == present` still holds, because the jump landed ON
/// an attribute rather than PAST one. Two assertions on the walk's own state close it,
/// both free on the tree as it stands:
///
///   * the line a skipped item stops on must hold nothing but its closer
///     ([`only_a_closer`]) — a boundary that lands mid-item is not a boundary;
///   * the walk carries its own brace DEPTH across the region it keeps, and an attribute
///     met at any depth other than zero means the walk is inside an item it thinks it
///     finished. A `#[cfg(test)]` attribute at depth 0 is the only shape a correct walk
///     can meet, so this makes a jump OVER an attribute structurally impossible rather
///     than merely unlikely (measured: all 17 live attributes sit at depth 0).
fn production_region_lines(stripped: &[(usize, String)], source: &Path) -> Vec<(usize, String)> {
    let mut region: Vec<(usize, String)> = Vec::new();
    let mut consumed = 0;
    // The walk's brace depth ACROSS the lines it keeps — 0 whenever the scan is between
    // items, which is where every `#[cfg(test)]` attribute must be found.
    let mut depth = 0i32;
    let mut i = 0;
    while i < stripped.len() {
        if stripped[i].1.trim().starts_with("#[cfg(test)]") {
            let seen_at = stripped[i].0;
            assert!(
                depth == 0,
                "Invariant (the layering census must not go blind): `{}` carries a \
                 `#[cfg(test)]` attribute on line {seen_at} at brace DEPTH {depth}, not \
                 depth 0 — the region walk is INSIDE an item when it meets the attribute, \
                 which means an earlier `skip_item` returned early or late and the depth \
                 it left behind is not the depth the file is really at. Every line between \
                 that item's true end and this attribute would be certified clean without \
                 being read, so this is a refusal. Either an item is genuinely attributed \
                 inside another item (move the `#[cfg(test)]` item to the top level, which \
                 is where all 17 in `agent/` sit today), or `skip_item`/`brace_delta` lost \
                 sync with a brace shape the line-scanner cannot see through — a brace in \
                 a `'…'` char literal, or a raw string with an odd interior quote count, \
                 both stated limits of [`brace_delta`] — and the fix belongs there.",
                source.display(),
            );
            consumed += 1;
            let (next, ended_at_brace) = skip_item(stripped, i, source);
            assert!(
                next > i,
                "Invariant (the layering census must not go blind): `skip_item` made no \
                 progress past the `#[cfg(test)]` at {source:?} (index {i} -> {next}), \
                 so the region loop would spin on it forever. A boundary that cannot \
                 advance is not a boundary.",
            );
            let last = stripped[next - 1].1.trim();
            assert!(
                only_a_closer(last, ended_at_brace),
                "Invariant (the layering census must not go blind): the `#[cfg(test)]` \
                 item at `{}` line {seen_at} was skipped as ending on line {} — `{last}` \
                 — but that line owns more than the item's closer, so the scan did not \
                 find the item's end, it found SOME line where the brace count happened \
                 to return to zero. A lone closing brace inside a char literal below the \
                 item does exactly \
                 that, and everything between the item's real end and that line drops out \
                 of the production region unseen while the consumed-versus-present \
                 reconciliation stays green, because the jump landed ON an attribute and \
                 not past one. Either the item's braces really are unbalanced (fix the \
                 file), or `brace_delta` is blind to a brace shape in it — a `'…'` char \
                 literal, or a raw string with an odd interior quote count, both stated \
                 limits — and the fix belongs there.",
                source.display(),
                stripped[next - 1].0,
            );
            i = next;
            continue;
        }
        depth += brace_delta(stripped[i].1.trim());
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
/// first odd file passes for the wrong reason. The FIVE blindness refusals — an item that
/// never closes, a scan that swallows the next attribute, an attribute met at a non-zero
/// brace depth, a boundary line owning more than its closer, and an item the scanner cannot
/// bound because its first line is brace-neutral while holding a `{` — live in
/// [`production_region_lines`] and [`skip_item`], which the planted tests drive directly.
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
    // under `src/agent` (33 including test targets) and 5,108 production code lines —
    // and note which of those numbers is a FLOOR and which is a MEASUREMENT: the
    // instrument is "a walk that read almost nothing must not certify an empty corpus",
    // so the floors sit far under the figures and only the figures are quoted. Both sit
    // well below them, so adding a file can never redden them, and a walk that resolves
    // somewhere else, stops descending, or truncates every file at a mid-file
    // `#[cfg(test)]` reads ~nothing and would otherwise certify an empty corpus as clean.
    // Every ABSENCE invariant is true of nothing on a blind scan.
    //
    // WHAT THESE FLOORS DO NOT CATCH, stated because the margin is real: 4,000 against
    // a measured 5,108 is roughly a fifth of slack, so ONE file truncated by a runaway
    // `#[cfg(test)]` item stays comfortably above the floor. The floor is a blackout
    // detector, not a truncation detector — catching a truncation is the job of the FIVE
    // refusals in [`production_region_lines`] and [`skip_item`] (an item that never
    // closes, a scan that swallows the next attribute, an attribute met at a non-zero
    // brace depth, a boundary line owning more than its closer, and an item whose first
    // line is brace-neutral while holding a `{`), and each is planted with its own control
    // by the five refusal tests in this file. Do not read this floor
    // as the answer to that failure mode.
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

/// Pull the panic message out of a [`std::panic::catch_unwind`] result, or fail saying
/// the region CAME BACK instead — which for these fixtures is the finding, not a detail.
/// Each refusal test names the marker that identifies ITS arm, because the five arms are
/// neighbours in one boundary check (three in the region loop, two in [`skip_item`]) and a
/// fixture that reddens the wrong one proves nothing.
fn refusal_message(
    outcome: Result<Vec<(usize, String)>, Box<dyn std::any::Any + Send>>,
    fixture: &str,
) -> String {
    match outcome {
        Ok(region) => panic!(
            "`{fixture}` was REFUSED by nothing — the region kept {} line(s) {:#?} and \
             returned normally, so whatever this fixture plants went unseen. That is the \
             blind answer this file exists to refuse.",
            region.len(),
            region
                .iter()
                .map(|(n, t)| format!("{n}:{t}"))
                .collect::<Vec<_>>(),
        ),
        Err(panic) => panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
            .expect("every refusal in this file panics with a message"),
    }
}

/// THE SWALLOW ARM, PLANTED. The reconciliation between the attributes CONSUMED and those
/// PRESENT existed in the file with no fixture at all: deleting the whole `let present` …
/// `assert!` block left `cargo test --test agent_layering_census` at `4 passed; 0 failed`.
/// A refusal no test can reach is not a refusal, it is a comment, so this fixture is the
/// difference between the two.
///
/// The shape is the runaway's, one notch further: TWO `#[cfg(test)]` items, the first
/// holding a `'{'` char literal that holds the scan open past its own end. That scan
/// steps clean over the SECOND attribute — `present` is 2, `consumed` is 1 — and the
/// production violation sitting between them leaves the region unread.
#[test]
fn a_cfg_test_item_that_swallows_the_next_attribute_is_refused_not_skipped() {
    // ── HALF ONE: the swallow REFUSES, and refuses with the RECONCILIATION's message.
    // `NEVER CLOSES` is the runaway arm's wording and this item does close, just late;
    // `brace DEPTH` is the depth arm's. Asserting which one fired is the whole point —
    // without it the fixture could be reddening a neighbour and reading as proof.
    let swallowed = "fn above() {}\n\
        #[cfg(test)]\n\
        mod a {\n\
          fn t() {\n\
            let _open = '{';\n\
          }\n\
        }\n\
        fn production_between_the_two() { let _ = crate::commands::x(); }\n\
        #[cfg(test)]\n\
        mod b {\n\
          fn t2() {}\n\
        }\n\
        }\n";
    let message = refusal_message(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            production_region_lines(&strip_comments(swallowed), Path::new("swallowed.rs"))
        })),
        "the two-attribute swallow",
    );
    assert!(
        message.contains("swallowed.rs")
            && message.contains("holds 2")
            && message.contains("reached only 1"),
        "the swallow refusal must name the source and BOTH counts — 2 present, 1 reached — \
         so the reader can see the jump and not just a failed assert; got {message:?}"
    );
    assert!(
        message.contains("stepped OVER the next"),
        "the swallow refusal must say the scan stepped over an attribute — the reconciliation \
         firing on its own does not say which shape caused it; got {message:?}"
    );
    assert!(
        !message.contains("NEVER CLOSES"),
        "this fixture's item DOES close, late, on the file's final closing brace, so the \
         runaway arm must not be what fired here — a test that reddens a neighbour is not \
         a test of this arm; got {message:?}"
    );

    // ── HALF TWO: the CONTROL. Same fixture, char literal removed, so the first item
    // closes where it really ends. Both attributes are now visited, the region reads past
    // both, and the guard's own collector reports the violation BETWEEN them — which is
    // the line half one proves is not lost.
    let both_seen = "fn above() {}\n\
        #[cfg(test)]\n\
        mod a {\n\
          fn t() {\n\
            let _count = 1;\n\
          }\n\
        }\n\
        fn production_between_the_two() { let _ = crate::commands::x(); }\n\
        #[cfg(test)]\n\
        mod b {\n\
          fn t2() {}\n\
        }\n";
    let region =
        production_region_lines(&strip_comments(both_seen), Path::new("swallow_control.rs"));
    assert_eq!(
        offenders(&[(PathBuf::from("swallow_control.rs"), region.clone())]),
        vec!["swallow_control.rs:8".to_string()],
        "with both attributes visited, the production line BETWEEN them must be in the \
         region and its violation reported — if this reports nothing, half one is proof \
         of nothing and the scanner cannot see the needle at all; kept {region:#?}",
    );
}

/// THE DEPTH ARM. A `#[cfg(test)]` attribute the walk meets at a brace depth other than
/// zero means the walk believes it finished an item it did not finish: it is standing
/// INSIDE one. That is the state every other refusal in this file depends on, and until
/// now nothing asserted it — the walk simply trusted the depth `skip_item` handed back.
///
/// On the tree as it stands this costs nothing: all 17 attributes in `agent/`'s 24
/// production files sit at depth 0, which is the only shape a correct walk can meet, so
/// the assertion passes today and makes a jump over an attribute structurally impossible
/// rather than merely unlikely.
#[test]
fn an_attribute_the_walk_meets_inside_an_item_is_refused() {
    // ── HALF ONE: the attribute is INSIDE `fn wrapper`'s braces, so the walk meets it at
    // depth 1. `#[cfg(test)]` on a nested item is not legal Rust anyway — which is the
    // point: the only way to reach this state is a scan out of sync with the file, and
    // then the lines between the item's true end and this attribute are certified clean
    // unread.
    let nested = "fn wrapper() {\n\
        let _data = 1;\n\
        #[cfg(test)]\n\
        mod inner {\n\
          fn t() {}\n\
        }\n\
        }\n\
        fn production_after() { let _ = crate::commands::x(); }\n";
    let message = refusal_message(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            production_region_lines(&strip_comments(nested), Path::new("nested.rs"))
        })),
        "the attribute met at depth 1",
    );
    assert!(
        message.contains("nested.rs") && message.contains("DEPTH 1"),
        "the depth refusal must name the source and the depth it found the attribute at; \
         got {message:?}"
    );
    assert!(
        !message.contains("NEVER CLOSES") && !message.contains("stepped OVER the next"),
        "the depth arm must be what fired here, not a neighbour — this fixture's item \
         closes and no attribute is skipped over; got {message:?}"
    );

    // ── HALF TWO: the CONTROL. Same text with `fn wrapper` closed before the attribute,
    // so the walk meets it at depth 0 — the shape every live attribute has. No refusal,
    // and the production line below the test module is read and reported.
    let top_level = "fn wrapper() {\n\
        let _data = 1;\n\
        }\n\
        #[cfg(test)]\n\
        mod inner {\n\
          fn t() {}\n\
        }\n\
        fn production_after() { let _ = crate::commands::x(); }\n";
    let region = production_region_lines(&strip_comments(top_level), Path::new("depth_control.rs"));
    assert_eq!(
        offenders(&[(PathBuf::from("depth_control.rs"), region.clone())]),
        vec!["depth_control.rs:8".to_string()],
        "with the attribute at depth 0 the walk must read past it and report the \
         production line below; kept {region:#?}",
    );
}

/// THE SELF-CONTAINED-ITEM ARM — the fifth desync shape, which slipped past the four
/// refusals above without needing any brace the scanner cannot see through.
///
/// The shape is a braced item that begins AND ends on the attribute's own item line:
/// `mod a { fn t() {} }`. [`skip_item`] starts that line at depth 0 and the line's brace
/// delta is 0, so it never leaves the depth it started at — the closer arm cannot fire
/// (no closer was ever crossed, the line it stops on would have to be found first), the
/// runaway arm cannot fire (the scan reaches the end of the file back at depth 0, not
/// still open), the depth arm cannot fire (the next attribute is met at depth 0), and the
/// swallow reconciliation cannot fire (every attribute is still visited). Measured before
/// this arm existed: the fixture below kept **0 lines**, reported **0 violations** and
/// returned normally — every production line below the attribute was attributed to the
/// test item and certified clean unread.
///
/// The refusal is deliberate and so is NOT supporting the shape. A line that is
/// brace-neutral while holding a `{` is exactly as consistent with "the item is self-
/// contained here" as with "the scan landed here already out of sync", and this scanner
/// has no way to tell those apart — so returning `j + 1` would make the guard CONFIDENT
/// about an extent it never verified, which is the failure this file was written to
/// remove. What it costs today: NOTHING. Measured across all 17 `#[cfg(test)]` attributes
/// in `agent/`'s 24 production files the item-line shapes are opens-brace 10 (delta +1),
/// braceless-`;`-terminated 4 (the `;` arm), and wrapped-signature 3 (no `{` on the item
/// line, so they keep walking) — **zero** occurrences of this shape, and no such line
/// anywhere in `src-tauri/src/`. The arm is LATENT protection, not a live hole: it closes
/// the blind spot before anyone can write the file that walks into it.
#[test]
fn a_self_contained_braced_item_on_the_attribute_line_is_refused() {
    // ── HALF ONE: the self-contained item REFUSES. One production violation sits BELOW
    // it and is never read, which is precisely what the arm refuses to certify.
    let self_contained = "#[cfg(test)]\n\
        mod a { fn t() {} }\n\
        fn prod() { let _ = crate::commands::x(); }\n\
        fn later() {\n\
          let _c = 1;\n\
        }\n";
    // FIXTURE INTEGRITY FIRST. Half one asserts a refusal, and a refusal happens whatever
    // the fixture holds — so a fixture whose needle had rotted into a comment, or away
    // entirely, would still "prove" the arm. Both checks below are on the text half one
    // actually hands the scanner: the raw literal, and what survives comment stripping.
    assert!(
        self_contained.contains(IPC_LAYER),
        "the fixture's raw text must contain the needle `{IPC_LAYER}`, or half one is \
         refusing a fixture that plants nothing"
    );
    let stripped_fixture = strip_comments(self_contained);
    assert!(
        stripped_fixture.iter().any(|(_, t)| t.contains(IPC_LAYER)),
        "the needle must survive comment stripping, so what this fixture withholds is a \
         CODE occurrence and not prose; kept {stripped_fixture:#?}"
    );

    let message = refusal_message(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            production_region_lines(&stripped_fixture, Path::new("self_contained.rs"))
        })),
        "the self-contained braced item on the attribute's item line",
    );
    assert!(
        message.contains("self_contained.rs") && message.contains(":1"),
        "the refusal must name the source and the line its `#[cfg(test)]` attribute sits \
         on, so the reader can go straight to it; got {message:?}"
    );
    assert!(
        message.contains("SELF-CONTAINED braced item") && message.contains("mod a { fn t() {} }"),
        "the refusal must say WHICH shape it refused and QUOTE the line it refused to \
         bound — a brace-neutral line holding a `{{` is the whole diagnosis; got {message:?}"
    );
    // Arm attribution, in the file's established style: the four arms are neighbours and
    // a fixture that reddens one of them instead of this one proves nothing.
    assert!(
        !message.contains("NEVER CLOSES")
            && !message.contains("stepped OVER the next")
            && !message.contains("brace DEPTH")
            && !message.contains("owns more than the item's closer"),
        "this arm must be what fired here, not the runaway, the swallow, the depth or the \
         closer arm — this fixture satisfies all four of those and is exactly why it needed \
         an arm of its own; got {message:?}"
    );

    // ── HALF TWO: the CONTROL. The SAME text with the item split across lines, so the
    // item line opens a brace and the closer is a line the scan can verify. Nothing is
    // refused, the region reads past the item, and the violation below it is REPORTED —
    // which proves half one refuses about the boundary and not about the needle, and that
    // the arm does not touch the shape every live `agent/` item uses.
    let split = "#[cfg(test)]\n\
        mod a {\n\
          fn t() {}\n\
        }\n\
        fn prod() { let _ = crate::commands::x(); }\n\
        fn later() {\n\
          let _c = 1;\n\
        }\n";
    let region = production_region_lines(
        &strip_comments(split),
        Path::new("self_contained_control.rs"),
    );
    assert_eq!(
        offenders(&[(PathBuf::from("self_contained_control.rs"), region.clone())]),
        vec!["self_contained_control.rs:5".to_string()],
        "with the item split across lines the walk must read past it and report the \
         production violation below; kept {region:#?}",
    );
}

/// THE CLOSER ARM — the shape the reconciliation is blind to, and the one that made this
/// file's completeness claim false. This fixture used to be refused by NEITHER arm: the
/// `'{'` in the test module holds the scan open, the `'}'` char literal further down pulls
/// the depth back to zero on a line that is NOT the item's closer, and the region keeps
/// line 1 alone with `violations = []`. `consumed == present` holds, because the jump
/// landed ON an attribute rather than past one — so the swallow reconciliation cannot see
/// it, and the production violation in the middle is certified clean unread.
///
/// What closes it is a claim about the boundary rather than about counts: the line a
/// skipped item stops on must own nothing but that item's closer. All 17 live boundaries
/// satisfy it (13 land on a lone `}`, 4 on a `;`-terminated `mod tests;` / `use`), so this
/// too is free on a healthy tree.
#[test]
fn an_item_that_ends_on_a_line_owning_more_than_its_closer_is_refused() {
    // ── HALF ONE: the desync REFUSES now. Note the `'}'` char literal on the last line —
    // it is what returns the depth to zero, and it is two functions below the item the
    // attribute governs.
    let desync = "fn above() {}\n\
        #[cfg(test)]\n\
        mod tests {\n\
          fn t() { let _open = '{'; }\n\
        }\n\
        fn production_violation() { let _ = crate::commands::settings::list_tools(); }\n\
        fn later() { let _close = '}'; }\n";
    let message = refusal_message(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            production_region_lines(&strip_comments(desync), Path::new("desync.rs"))
        })),
        "the item that ends mid-line inside a later function",
    );
    assert!(
        message.contains("desync.rs") && message.contains("owns more than the item's closer"),
        "the closer refusal must name the source and say the boundary line owns more than a \
         closer; got {message:?}"
    );
    assert!(
        message.contains("fn later()"),
        "the closer refusal must QUOTE the line it refused to stop on — that line is the \
         whole diagnosis; got {message:?}"
    );
    assert!(
        !message.contains("NEVER CLOSES") && !message.contains("stepped OVER the next"),
        "the closer arm must be what fired, not the runaway or the swallow — this is the \
         shape the swallow cannot see, so a test that reddens the swallow instead proves \
         the wrong thing; got {message:?}"
    );

    // ── HALF TWO: the CONTROL. Same text, char literal gone, so the item closes on its
    // own `}`. Nothing is refused, the region keeps the two production functions below
    // it, and the violation is reported — which is what makes half one a refusal about
    // the boundary and not about the needle.
    let aligned = "fn above() {}\n\
        #[cfg(test)]\n\
        mod tests {\n\
          fn t() { let _count = 1; }\n\
        }\n\
        fn production_violation() { let _ = crate::commands::settings::list_tools(); }\n\
        fn later() { let _close = '}'; }\n";
    let region = production_region_lines(&strip_comments(aligned), Path::new("closer_control.rs"));
    assert_eq!(
        offenders(&[(PathBuf::from("closer_control.rs"), region.clone())]),
        vec!["closer_control.rs:6".to_string()],
        "with the item closing where it really ends, both production lines below it must \
         be read and the violation reported; kept {region:#?}",
    );
}
