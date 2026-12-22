//! The model-facing OUTPUT policy for the exec tools (context-controls Task 4).
//!
//! Bash captures at most 100 KiB of combined stdout+stderr
//! (`bash::MAX_OUTPUT_BYTES`); find/grep cap their result lines under the
//! existing `max_results` / `-m` behaviour. When the CAPTURED output is large,
//! the model does not need all of it in its context: the executor saves the
//! captured bytes under the session's tool-results directory and returns a
//! bounded head/tail receipt instead. This module is the PURE half of that
//! policy — threshold selection, the conservative token estimate, and the
//! UTF-8-safe excerpt slicing. The I/O half (writing the file, the receipt
//! text, the details metadata) lives in [`super::saved_outputs`].
//!
//! The estimate is DELIBERATELY conservative: one token ≈ four characters is
//! the industry rule of thumb, and it is used here as an UPPER bound on the
//! token count so the threshold trips EARLY rather than late. No runtime
//! token-reduction claim is made — this is an enforceable context bound, not
//! a measured saving.

/// The estimated-token threshold above which captured output is saved and
/// replaced by a bounded receipt (4,000 tokens ≈ 16,000 characters at the
/// conservative character/4 estimate).
pub const SAVE_THRESHOLD_TOKENS: usize = 4_000;

/// The visible excerpt budget inside a receipt (2,000 tokens ≈ 8,000
/// characters): the head and tail the model actually sees, split around an
/// omission marker.
pub const EXCERPT_BUDGET_TOKENS: usize = 2_000;

/// The omission marker between the head and the tail of an excerpt. It is a
/// single line so the receipt reads as "middle elided" at a glance. It is
/// deliberately neutral about storage: saved and unsaved receipts share the
/// same excerpt, so it must not claim that a full copy was saved.
pub const OMISSION_MARKER: &str = "\n… [middle omitted] …\n";

/// The conservative token estimate for a byte slice: characters / 4,
/// rounded UP so the estimate never under-reports. Invalid UTF-8 bytes count
/// as one character each (the lossy view the executor shows the model).
///
/// PURE — unit-tested below.
pub fn estimate_tokens(bytes: &[u8]) -> usize {
    let chars = String::from_utf8_lossy(bytes).chars().count();
    chars.div_ceil(4)
}

/// Whether captured `output` is large enough to be saved and receipted rather
/// than shown in full: its estimated token count is ABOVE
/// [`SAVE_THRESHOLD_TOKENS`]. Output AT the threshold is still shown in full
/// (the threshold is "above", not "at or above").
///
/// PURE — unit-tested below.
pub fn should_save(bytes: &[u8]) -> bool {
    estimate_tokens(bytes) > SAVE_THRESHOLD_TOKENS
}

/// A UTF-8-safe head/tail excerpt of `bytes` within the visible budget of
/// [`EXCERPT_BUDGET_TOKENS`] tokens.
///
/// The budget is split evenly: half for the head, half for the tail. Each
/// half is sliced on a CHAR boundary (never a byte boundary inside a
/// multi-byte sequence), and when the content is larger than the budget the
/// two halves are joined with [`OMISSION_MARKER`]. When the content fits the
/// budget whole, it is returned unchanged (no marker — nothing was omitted).
///
/// The returned string is always valid UTF-8, and its estimated token count
/// never exceeds the budget plus the marker's own (small) cost.
///
/// PURE — unit-tested below.
pub fn head_tail_excerpt(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let budget_chars = EXCERPT_BUDGET_TOKENS * 4;
    if text.chars().count() <= budget_chars {
        return text.into_owned();
    }
    // Split the budget evenly between head and tail. `chars().count()` is
    // O(n) but the input is bounded by the 100 KiB capture ceiling, so this
    // is a bounded scan, not an unbounded one.
    let total = text.chars().count();
    let half = budget_chars / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(total.saturating_sub(half)).collect();
    format!("{head}{OMISSION_MARKER}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_tokens_is_conservative_characters_over_four() {
        // 8 ASCII chars -> 2 tokens (8/4).
        assert_eq!(estimate_tokens(b"abcdefgh"), 2);
        // 9 chars -> 3 tokens (rounded UP, never under-reported).
        assert_eq!(estimate_tokens(b"abcdefghi"), 3);
        // Empty -> 0.
        assert_eq!(estimate_tokens(b""), 0);
        // A multi-byte character counts as ONE character, not its byte
        // length: "é" is 2 bytes but 1 char -> 1 token (1/4 rounded up).
        assert_eq!(estimate_tokens("é".as_bytes()), 1);
        // Invalid UTF-8 still counts (lossy, one char per bad byte run).
        assert!(estimate_tokens(&[0xff, 0xfe]) >= 1);
    }

    #[test]
    fn threshold_is_above_not_at() {
        // Exactly SAVE_THRESHOLD_TOKENS*4 chars -> exactly the threshold ->
        // NOT saved (shown in full).
        let at = vec![b'x'; SAVE_THRESHOLD_TOKENS * 4];
        assert_eq!(estimate_tokens(&at), SAVE_THRESHOLD_TOKENS);
        assert!(!should_save(&at));
        // One char over -> above the threshold -> saved.
        let over = vec![b'x'; SAVE_THRESHOLD_TOKENS * 4 + 4];
        assert!(should_save(&over));
        // Well under -> shown in full.
        assert!(!should_save(b"short output"));
    }

    #[test]
    fn excerpt_returns_short_content_unchanged_without_marker() {
        let out = head_tail_excerpt(b"hello world");
        assert_eq!(out, "hello world");
        assert!(!out.contains("omitted"));
    }

    #[test]
    fn excerpt_of_large_content_is_bounded_and_carries_the_marker() {
        // 40,000 chars — far over the 8,000-char visible budget.
        let big = "x".repeat(40_000);
        let out = head_tail_excerpt(big.as_bytes());
        assert!(
            out.contains("[middle omitted]"),
            "the excerpt names the omission"
        );
        assert!(
            !out.contains("full output saved"),
            "the excerpt must not claim that the full output was saved"
        );
        // The visible characters stay within the budget (plus the marker).
        // Strip the marker first, then count the content characters.
        let content = out.replace(OMISSION_MARKER, "");
        let visible: usize = content.chars().count();
        assert!(
            visible <= EXCERPT_BUDGET_TOKENS * 4,
            "visible chars {visible} exceed the {}-char budget",
            EXCERPT_BUDGET_TOKENS * 4
        );
        // The head and tail are the actual content ends.
        assert!(out.starts_with('x'));
        assert!(out.ends_with('x'));
    }

    #[test]
    fn excerpt_never_splits_a_multibyte_character() {
        // Fill with a 4-byte char (😀) so a naive byte-slice would cut it.
        let big = "😀".repeat(10_000);
        let out = head_tail_excerpt(big.as_bytes());
        // The result must be valid UTF-8 (it is a String by construction) and
        // must not contain a replacement char from a cut sequence.
        assert!(
            !out.contains('\u{fffd}'),
            "no replacement char: a cut sequence"
        );
        // And it still carries the marker.
        assert!(out.contains("omitted"));
    }

    #[test]
    fn excerpt_handles_invalid_utf8_without_panicking() {
        let mut big = vec![b'a'; 20_000];
        big.extend_from_slice(&[0xff, 0xfe, 0xfd]);
        big.extend_from_slice(&vec![b'b'; 20_000]);
        let out = head_tail_excerpt(&big);
        assert!(out.contains("omitted"));
    }

    #[test]
    fn receipt_budget_constants_are_the_documented_values() {
        assert_eq!(SAVE_THRESHOLD_TOKENS, 4_000);
        assert_eq!(EXCERPT_BUDGET_TOKENS, 2_000);
    }
}
