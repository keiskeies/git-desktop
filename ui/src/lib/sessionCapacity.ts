/**
 * Bounds of the open-repository-tab cap (`behavior.maxOpenRepos`, DESIGN.md 4.7
 * 「默认最多 10 个仓库标签」 surfaced as a setting). They mirror
 * `MAX_OPEN_REPOS_MIN` / `MAX_OPEN_REPOS_MAX` / `DEFAULT_MAX_OPEN_REPOS` in
 * core/src/settings.rs, which is the authority: `Settings::normalize` clamps
 * every value -- loaded from settings.json or typed into the dialog -- with
 * `.clamp(MIN, MAX)`, so a stored 250 becomes this maximum before the engine
 * acts on it. The UI repeats the range only so the control cannot offer a value
 * the engine would silently change (same reasoning as lib/restoreBounds.ts and
 * lib/diffContext.ts).
 *
 * The bounds come from measured numbers, recorded on the Rust side:
 * - minimum 2: 4.7 promises one Active tab plus the tab the user switched away
 *   from parked (Suspended, resumed on switch-back); one slot could only *close*
 *   the first tab, and 挂起 would never happen;
 * - maximum 88: one Active tab at its budgeted 150MB (5.6 / §3, measured 141.8MB
 *   idle) plus one Suspended tab at the measured <= 10MB each (5.6 row, `bench
 *   suspend`, D37) inside a 1GB workspace envelope: 150 + 10 x (N - 1) <= 1024
 *   gives N <= 88.
 *
 * The default is the design default (the engine's own fallback constant), so a
 * never-configured workspace behaves exactly like every workspace before the
 * setting existed.
 */
export const MAX_OPEN_REPOS_MIN = 2;
export const MAX_OPEN_REPOS_MAX = 88;
export const DEFAULT_MAX_OPEN_REPOS = 10;
