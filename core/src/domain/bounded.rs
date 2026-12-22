//! The one implementation of DESIGN.md 4.5's rule that a bounded answer says whether more
//! exists (D143).
//!
//! Std-only, like every module in this layer (4.12.2).
//!
//! The rule is trivial to state — fetch one row past the page, report the page, and let the
//! extra row answer 「还有吗?」— which is exactly why it was written five times. Each copy was
//! correct, and each copy was a place where a future change had to be made again: `has_more`
//! is now on six DTOs, and the split existed in three shapes (`found.len() > limit` +
//! `take`, `commits.len() > limit` + `truncate`, and an in-adapter
//! `limit.saturating_add(1)` with the trim left to the caller). A rule with five
//! implementations is five chances to update four of them.
//!
//! Deliberately *not* here: the `cap()` family (`domain/ignored.rs`, `domain/checkout.rs`,
//! `domain/stash.rs`, `domain/hunk_revert.rs`). Those fetch everything, sort, and cut — so
//! their flag answers 「我切掉了东西」 from a length the caller already had, and which rows
//! survive is a decision of its own (sorting before the cut, so the visible set is a stable
//! prefix rather than whatever order the engine walked). This module's flag answers 「还有我
//! 没取的东西」 from a row that was fetched on purpose. Same-looking booleans, different
//! evidence: folding them together would let a caller satisfy `has_more` with a list that was
//! never over-fetched, which is the silent truncation D143 exists to remove.
//!
//! Also not here, for the mirror-image reason: the two reads whose source is already a
//! fully-held collection. `app::oplog::for_repo` walks an in-memory log and answers with
//! `skip(limit).next().is_some()` — a peek at the next element that costs nothing, where
//! routing through this type would mean asking the *source* for `limit + 1` clones it cannot
//! produce without materialising the page twice. `domain/logwalk` reports `has_more` from the
//! frontier it has to keep anyway for paging. Both would satisfy [`Page`] by lie: they can
//! report the boolean without ever over-fetching, which is exactly the claim this type is
//! supposed to make impossible.

/// Splits an over-fetched batch into the page to show and the boundary to report.
///
/// `rows` must come from a fetch of `limit + 1` — [`overfetch`] is the only place that number
/// is written. Anything shorter and a full-looking page is reported as complete, which is the
/// failure mode this type exists to prevent; nothing here can detect it, because a short batch
/// and an exhausted one are the same bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page<T> {
    /// At most `limit` items, in the order the adapter returned them.
    pub items: Vec<T>,
    /// Whether the batch held a row past the page, i.e. whether more remains to fetch.
    pub has_more: bool,
}

impl<T> Page<T> {
    /// Reports the first `limit` of `rows` and whether the fetch found one more.
    pub fn from_overfetch(rows: Vec<T>, limit: usize) -> Self {
        let has_more = rows.len() > limit;
        let mut items = rows;
        items.truncate(limit);
        Self { items, has_more }
    }
}

/// The depth to ask an adapter for when `limit` rows are to be shown.
///
/// One row, never a page: the answer is a boolean, so the cheapest evidence that proves it is
/// one item of extra walk — measured on the file-history lane as one commit rather than one
/// page (DESIGN.md D143 ②). `saturating_add` because `limit` is caller-supplied and the page
/// size is clamped elsewhere, not here; a `usize::MAX` request must degrade to 「everything
/// you have」 rather than wrap to 0 and silently answer 「没有更多」.
pub const fn overfetch(limit: usize) -> usize {
    limit.saturating_add(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extra_row_is_reported_and_never_shown() {
        let page = Page::from_overfetch(vec![1, 2, 3], 2);
        assert!(page.has_more, "the third row proves a next page exists");
        assert_eq!(
            page.items,
            vec![1, 2],
            "the probe row is not part of the answer"
        );
    }

    #[test]
    fn an_exactly_full_page_is_complete_not_truncated() {
        // The case a length check gets wrong: 「got a whole page」 and 「there is more」 are
        // different claims, and only the extra row distinguishes them.
        let page = Page::from_overfetch(vec![1, 2], 2);
        assert!(!page.has_more);
        assert_eq!(page.items, vec![1, 2]);
    }

    #[test]
    fn a_deeper_batch_still_reports_one_boolean_and_one_page() {
        // Adapters are allowed to hand back more than the probe asked for (a lane that
        // ignores the limit must not turn into a wrong `has_more`).
        let page = Page::from_overfetch(vec![1, 2, 3, 4, 5], 2);
        assert!(page.has_more);
        assert_eq!(page.items.len(), 2);
    }

    #[test]
    fn an_empty_batch_is_an_empty_complete_page() {
        let page = Page::<u8>::from_overfetch(Vec::new(), 10);
        assert!(page.items.is_empty());
        assert!(!page.has_more, "nothing fetched means nothing was cut");
    }

    #[test]
    fn overfetch_asks_for_exactly_one_more_and_never_wraps() {
        assert_eq!(overfetch(0), 1);
        assert_eq!(overfetch(100), 101);
        assert_eq!(
            overfetch(usize::MAX),
            usize::MAX,
            "wrapping to 0 would answer 「没有更多」 for a full repository"
        );
    }
}
