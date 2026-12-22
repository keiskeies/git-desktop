/**
 * One page depth for the three one-shot history dialogs — 文件历史 (2.9.11),
 * Reflog (2.9.8) and 操作历史 (2.9.4) — and therefore the number their
 * "only the newest N are listed" sentence prints when `hasMore` says the answer
 * continues (DESIGN.md 4.5: a bounded answer names its bound).
 *
 * # Why one constant for three dialogs
 *
 * They are one family on disk: one container rule (`.ag-filehistory-list,
 * .ag-reflog-list, .ag-ophistory-list` share `max-height: 440px; overflow: auto`
 * in `styles/app.css`), one keyboard model (`useListNav` over every loaded row),
 * and one shape — no virtualiser, no Load-more, so the page asked for *is* the
 * whole list the user can reach. A family that answers "only the newest N" with
 * three different N is the inconsistency the user actually sees; the number is
 * part of the sentence, so it is one number.
 *
 * # Why 100
 *
 * Two bounds, and the number sits at the tighter one rather than being picked
 * between them:
 *
 * 1. **The engine's own ceiling for the strictest lane.** 操作历史 is clamped to
 *    `MAX_OPLOG_PAGE` (`core/src/app/oplog.rs`), whose value is derived from the
 *    message cap — an undo record carries two full ref snapshots, so it is the one
 *    bounded read whose payload grows with the repository. Asking past a clamp is
 *    the single failure mode a page size must not have: the answer arrives cut
 *    while the sentence still quotes what was asked. The pin in
 *    `__tests__/historyPage.test.ts` reads both Rust literals, so this cannot
 *    drift past either clamp while the copy keeps printing it — the
 *    `PUSH_PREVIEW_LIMIT` mechanism in `pushPreview.ts`.
 * 2. **First paint, not payload.** The cap does not decide this number: an
 *    over-cap answer is split into frames, not shrunk (D141), so a deeper page
 *    costs rows in the DOM rather than fewer rows on screen. These dialogs render
 *    every loaded row, which is the same cost `CompareDialog`'s own page already
 *    accepts at this size for the same fixed-viewport/no-virtualiser reason —
 *    100 rows at the 24 px and 32 px row heights of these lists is ≈2.4–3.2k px
 *    inside a 440 px box, ~15 rows visible and the rest reached by scrolling the
 *    list, which is free per row.
 *
 * It is deliberately far below the timeline's `LOG_ROW_BUDGET`
 * (`store/logStore.ts`) and the engine's `MAX_LOG_PAGE`: both size an *infinite
 * scroll*, where the page is a fetch unit. Here the page is the entire answer, and
 * `hasMore` — not a bigger page — is what keeps that answer honest.
 */
export const HISTORY_PAGE_SIZE = 100;
