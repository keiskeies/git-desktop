/**
 * Bounds of the two "how much comes back at startup" settings (2.13.1 行为 /
 * 2.13.3 会话与草稿). They mirror `DEFAULT_RESTORE_DIFF_TABS` and
 * `MAX_RESTORE_TABS` in core/src/settings.rs, which is the authority: the engine
 * clamps every value -- loaded from settings.json or typed into the dialog -- with
 * `.min(...)`, so a stored `99` becomes this number before the UI ever sees it. The
 * UI repeats the range only so the control cannot offer a value the engine would
 * silently change (same reasoning as lib/diffContext.ts).
 *
 * Both ceilings are 5 for different reasons, recorded on the Rust side:
 * - diff tabs: DESIGN.md 2.13.3 fixes 「默认最多 5 个」 to keep startup jank-free,
 *   and each tab is one resolved diff (a content read) on the read lanes of 4.12.3;
 * - repository tabs: 挂起 is not implemented yet, so every restored tab keeps a
 *   live watcher and status engine against the §3 budgets (冷启动 TTI < 300ms,
 *   挂起仓库 ≤ 10MB). Five is the active tab plus one round of read lanes.
 *
 * The ceilings are independent settings, so they are separate constants even while
 * they happen to hold the same number -- changing one (for instance once 挂起
 * lands and more tabs become cheap) must not silently change the other.
 */
export const MAX_RESTORE_DIFF_TABS = 5;
export const MAX_RESTORE_TABS = 5;

/** Defaults, kept separate from the ceilings for the same reason. */
export const DEFAULT_RESTORE_DIFF_TABS = MAX_RESTORE_DIFF_TABS;
export const DEFAULT_RESTORE_OPEN_TABS = MAX_RESTORE_TABS;
