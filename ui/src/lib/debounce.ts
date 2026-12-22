/**
 * The one debounce for "the user is typing and each answer costs a git read".
 *
 * Two surfaces need it — the log filter bar (2.4.2) and the patch preview
 * (2.14.3) — and they must agree, because the difference the user perceives is
 * only "this field answers as fast as that one does". The value comes from
 * DESIGN.md M3 Step 20, which fixes 250 ms for the filter input; the patch side
 * inherits it rather than inventing its own.
 *
 * Why trailing rather than leading: every keystroke would otherwise spawn a git
 * process, and a preview that answers mid-word describes text the user has
 * already deleted. Why not the 500 ms of 2.13.3: that is the commit-draft
 * *write*, where the cost of an extra save is a disk hit; here an extra cycle is
 * a process spawn, and a slow answer reads as a dead field.
 *
 * Measured cost of the thing being debounced (git 2.56, Windows, `git apply
 * --numstat -z --summary --check` over stdin): ~10 ms for a six-file patch, ~25
 * ms for a 200-file / 709 KB one, ~26 ms for the worst refusal chain (three
 * spawns). At 250 ms the in-flight probe is always finished before the next
 * attempt, so a typing burst costs at most one spawn per pause and never queues.
 */
export const GIT_INPUT_READ_DEBOUNCE_MS = 250;
