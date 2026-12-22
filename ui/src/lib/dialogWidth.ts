/**
 * Width for `modal.confirm` dialogs whose body is a list of repository paths.
 *
 * antd's default confirm width (410px) is sized for a sentence. These dialogs
 * (revert scope checklist, restore risk list, file-history blocked list) render
 * file paths — the longest ordinary strings in this app, and exactly what the
 * user must read before clicking a destructive OK.
 *
 * 520 is this app's established path-bearing-card width, not a new number: the
 * welcome card and the open-error card both use `width: 520px` (`styles/app.css`),
 * and the comment there records the reason — "a narrower one would wrap a
 * Windows path onto three lines". A confirm dialog full of paths has the same
 * constraint, so it takes the same value. One named source per shared number,
 * per the `PUSH_PREVIEW_LIMIT` convention (`lib/pushPreview.ts`); the CSS rules
 * keep their own literal because a stylesheet cannot import a TS constant.
 */
export const PATH_LIST_CONFIRM_WIDTH = 520;
