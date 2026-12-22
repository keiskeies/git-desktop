/**
 * Bounds of the diff context-lines setting (2.13.1 Diff "上下文行数"). These
 * mirror `CONTEXT_LINES_MIN`, `CONTEXT_LINES_MAX` and `DEFAULT_CONTEXT_LINES`
 * in core/src/settings.rs, which is the authority: the engine clamps every
 * value, loaded or typed, into this range and reports an out-of-range stored
 * setting as an issue. The UI repeats the range only so the control cannot
 * offer a value the engine would silently change.
 *
 * The lower bound is 1, not 0: a change without surrounding text cannot be
 * located or continued from, and hunks are grouped on a one-line gap, so 0
 * would behave like 1 anyway. The upper bound is the largest value the
 * mainstream GUI clients offer; past it every change merges into a single
 * hunk and the user wants the whole file, which is the external editor path.
 */
export const CONTEXT_LINES_MIN = 1;
export const CONTEXT_LINES_MAX = 20;
export const DEFAULT_CONTEXT_LINES = 3;
