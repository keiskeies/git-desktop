/**
 * The commit panel's history-menu depth (DESIGN.md 5.3 「历史消息」) and the one
 * amend pre-fill depth.
 *
 * # Why one constant for both numbers
 *
 * They are one lane on disk: a single read (`GitRead::recent_messages`) reachable
 * through one command, which the panel dispatches with three different `limit`s —
 * the 🕐 历史消息 menu twice (initial load and refresh, always the full depth) and
 * the amend pre-fill once. The panel also renders *every* message the answer carries
 * (the menu in `components/commit/CommitPanel.tsx` maps over `recentMessages` with no
 * slice), so the page asked for is the render size too: nothing else on screen says
 * how deep this menu goes, which is exactly the condition under which a second
 * literal survives a change to the first.
 *
 * # Why 20
 *
 * The engine clamps the requested depth into `1..=RECENT_MESSAGES_LIMIT` before the
 * read (`core/src/app/session.rs::recent_messages`), so this file's number has exactly
 * one right value: the clamp itself. Asking for less draws fewer rows than the engine
 * is willing to answer — a menu shorter than the feature — and asking for more is cut
 * silently, which is the one shape a read with no truncation sentence must never take.
 * The clamp's own value is derived where it is declared (5.3's compact menu; IDEA keeps
 * roughly 10–25), and at the menu's row height it is about a screenful
 * (`--ag-menu-row-h` in `theme/tokens.css` inside `--ag-menu-max-h`).
 * `__tests__/recentMessages.test.ts` reads the Rust literal rather than restating it,
 * so either side drifting alone fails a test instead of quietly resizing the menu
 * (`PUSH_PREVIEW_LIMIT`'s guard, same mechanism).
 *
 * # Why this depth prints no truncation sentence
 *
 * DESIGN.md 4.5 and D143 make a bounded answer name its bound, and this one
 * deliberately does not — and not because the menu is small. It scrolls like the three
 * dialogs above do (its host carries `max-height: min(70vh, 560px)` over 30 px rows,
 * `theme/tokens.css`, so a full page of 20 scrolls a little). The difference is what
 * the cut is: `HISTORY_PAGE_SIZE` is a page the UI chose *below* the engine's clamp,
 * so a deeper answer exists and the sentence is the only trace of it. Here the depth
 * **is** the engine's clamp, so asking for 21 returns 20 — there is no withheld rest to
 * announce, and a 「仅列出最新的 20 条」 would promise a 21st row that cannot exist.
 * Every row the answer carries is on screen or one scroll away, which is the condition
 * the sentence exists to repair. The bound stays in the engine constant and in this
 * file, where a reader who wonders can find it.
 */

/** Messages the history menu asks for, receives and draws. */
export const RECENT_MESSAGES_LIMIT = 20;

/**
 * The single HEAD subject pulled in when the amend checkbox (「修补上次提交」,
 * `commit.amend`) is switched on with an empty message box. One row is the whole
 * question — the amend starts from HEAD's own message rather than a menu of
 * candidates — and `limit: 1` keeps the engine from walking and de-duplicating
 * commits it would then throw away.
 */
export const HEAD_MESSAGE_DEPTH = 1;
