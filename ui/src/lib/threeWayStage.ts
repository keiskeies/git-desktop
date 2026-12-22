/**
 * The decision model behind the 3-way staging dialog (DESIGN.md 2.11.2 「Compare HEAD,
 * Staged and Local Versions」, 2.9.1 行级暂存的进阶).
 *
 * This file is deliberately free of React, of the store and of IPC, for one reason: the
 * mapping "what the middle column shows" → "what clicking Stage writes" is the one place
 * this dialog can be *wrong about the repository*, and it has to be testable without a
 * DOM. The project has no DOM test tooling, so logic that needs a browser to check is
 * logic that goes unchecked — and an off-by-one here stages lines the user never looked at.
 *
 * The rule the whole module enforces is one sentence: **the write stages exactly what the
 * middle column is showing.** That is why one function answers both halves: `choiceOf`
 * says which decision a region is on and `middleText` renders exactly that decision, so a
 * pane and a payload cannot disagree by construction.
 */
import type { ThreeWayAlignmentDto, ThreeWayChoiceDto, ThreeWayRegionDto } from '../api/types';

/* ------------------------------------------------------------------------- *
 * Line framing at the textarea boundary
 * ------------------------------------------------------------------------- */

/**
 * Region lines → the middle column's textarea value.
 *
 * The engine's `split_lines` (domain/diff.rs) strips each line's terminator, so joining
 * with `\n` reproduces the text without inventing a trailing newline the file may not have.
 * That is also why the trailing-newline fact is rendered separately (see `endingState`).
 */
export function toTextarea(lines: string[]): string {
  return lines.join('\n');
}

/**
 * Textarea value → region lines.
 *
 * One asymmetry is unavoidable and is deliberate: an empty box becomes *no lines*, not one
 * blank line. A textarea cannot tell those two apart (both render as a single empty row),
 * and "the region's content was deleted" is the reading the user can act on. Reaching a
 * one-blank-line region therefore means leaving its initial text alone, which the engine
 * supplied in the first place.
 */
export function fromTextarea(text: string): string[] {
  return text === '' ? [] : text.split('\n');
}

/** Line lists compare by content, never by identity: every render rebuilds arrays. */
export function sameLines(a: string[], b: string[]): boolean {
  if (a.length !== b.length) return false;
  for (let index = 0; index < a.length; index += 1) {
    if (a[index] !== b[index]) return false;
  }
  return true;
}

/* ------------------------------------------------------------------------- *
 * Decisions
 * ------------------------------------------------------------------------- */

/**
 * The engine's starting decision for a region, i.e. the state of a region nobody touched.
 *
 * It is read off `initialMiddle` — the payload's own statement of which side the middle
 * column starts from — rather than re-derived from `kind`, because re-deriving it makes a
 * second truth for one policy: the day the engine initialises a kind from something else, a
 * `kind` switch here would keep staging the old side while the pane showed the new one. The
 * arms cover the only three things the write lane can do:
 * - `keep_staged` / `take_local` map straight onto the same side reference, so an untouched
 *   region stays a *reference* — the write reads that side again instead of shipping bytes
 *   this dialog captured when it opened.
 * - `provide { version }` names the side it pre-filled: `staged` (what `threeway.rs` sends
 *   for `both_changed`) degrades to `keep_staged` and `local` to `take_local` rather than
 *   becoming an edit of identical bytes, so a region nobody touched is not counted as a
 *   change. `base` is the one case with no side reference to point at — the ancestor is
 *   context, never a staging target — so its text goes back as an edit, which is the honest
 *   wire shape.
 */
export function defaultChoice(region: ThreeWayRegionDto): ThreeWayChoiceDto {
  const start = region.initialMiddle;
  switch (start.type) {
    case 'keep_staged':
      return { type: 'keep_staged' };
    case 'take_local':
      return { type: 'take_local' };
    case 'provide':
      if (start.version === 'staged') return { type: 'keep_staged' };
      if (start.version === 'local') return { type: 'take_local' };
      return { type: 'edit', text: start.lines };
  }
}

/**
 * The decision a region is currently on: the user's override if there is one, else the
 * engine's start. Exported because the region header marks the button that is already in
 * effect, which is the same question the pane asks.
 */
export function choiceOf(
  region: ThreeWayRegionDto,
  overrides: ReadonlyMap<number, ThreeWayChoiceDto>,
): ThreeWayChoiceDto {
  return overrides.get(region.index) ?? defaultChoice(region);
}

/** What the middle column shows for a region on its current decision. */
export function middleText(
  region: ThreeWayRegionDto,
  overrides: ReadonlyMap<number, ThreeWayChoiceDto>,
): string[] {
  const choice = choiceOf(region, overrides);
  switch (choice.type) {
    case 'take_local':
      return region.local;
    case 'edit':
      return choice.text;
    case 'keep_staged':
      return region.staged;
  }
}

/** The middle column's starting text, i.e. what Reset puts back. */
export function initialText(region: ThreeWayRegionDto): string[] {
  return middleText(region, new Map());
}

/**
 * Regions the middle column accepts typing in.
 *
 * `stable` has nothing to decide — all three sides already agree, so editing it would be
 * authoring new content in a staging tool, which is what the source editor is for.
 * `both_same` is the case that *looks* editable and must not be: both sides changed to the
 * same thing, so there is no decision between them, and a text box there implies a choice
 * that does not exist.
 */
export function isEditable(region: ThreeWayRegionDto): boolean {
  return region.kind !== 'stable' && region.kind !== 'both_same';
}

/**
 * The 「\ No newline at end of file」 fact for one version.
 *
 * `null` is a third answer, not a falsy one: the side has no lines at all (an unstaged new
 * file's index side, a staged deletion's worktree side). Rendering that as "ends with a
 * newline" would claim a line the side does not have — the same class of lie as rendering a
 * withheld column as an empty one.
 *
 * It is a *file-level* fact (`ThreeWayEndingsDto` ships one per version, not one per
 * region), which is why the dialog states it once per column rather than at the bottom of a
 * region: this view renders only the regions that differ, so a region's last line is not
 * generally the file's last line.
 */
export function endingState(ends: boolean | null): 'present' | 'missing' | 'absent' {
  if (ends === null) return 'absent';
  return ends ? 'present' : 'missing';
}

/**
 * Whether a decision moves the index for this region.
 *
 * Mirrors the `applied` counter in `session.rs`, which compares the same bytes: a
 * `take_local` over an index that already holds the local text decided something that
 * changed nothing, and counting it would inflate the number the toast reads back. The UI can
 * answer it from the payload because a region carries both sides.
 */
export function contributes(region: ThreeWayRegionDto, choice: ThreeWayChoiceDto): boolean {
  switch (choice.type) {
    case 'keep_staged':
      return false;
    case 'take_local':
      return !sameLines(region.local, region.staged);
    case 'edit':
      return !sameLines(choice.text, region.staged);
  }
}

/* ------------------------------------------------------------------------- *
 * The user's edits
 * ------------------------------------------------------------------------- */

/**
 * Everything the user has changed about the partition, as two maps keyed by region index.
 *
 * Two maps rather than one because they arrive from different gestures and mean different
 * things: `choices` is a pressed button (a *side reference*, still resolved at write time)
 * and `drafts` is typed text (bytes, sent verbatim). Keeping them apart is what lets a
 * "Use local" click keep meaning "whatever the worktree holds now" after the user has typed
 * in that same region's box and then clicked the button.
 *
 * Precedence is last-action-wins, enforced by construction rather than by a rule: each
 * mutation deletes the other map's entry for that region.
 */
export interface ThreeWayEdits {
  drafts: ReadonlyMap<number, string>;
  choices: ReadonlyMap<number, ThreeWayChoiceDto>;
}

/** The state of a partition nobody has touched. */
export const pristineEdits: ThreeWayEdits = { drafts: new Map(), choices: new Map() };

/** Copy one map with a key removed (the maps are small; immutability keeps renders honest). */
function without<K, V>(map: ReadonlyMap<K, V>, key: K): Map<K, V> {
  if (!map.has(key)) return new Map(map);
  const next = new Map(map);
  next.delete(key);
  return next;
}

/**
 * A region's own override, resolved from the two maps.
 *
 * Typed text that reproduces the starting text yields *no* override rather than an `edit` of
 * identical bytes: same bytes on the wire, but it keeps `pending` honest and — the part that
 * matters — it puts a `changed_local` region back on the `take_local` *side reference*, so
 * the write still follows the worktree.
 */
export function overrideFor(region: ThreeWayRegionDto, edits: ThreeWayEdits): ThreeWayChoiceDto | undefined {
  const draft = edits.drafts.get(region.index);
  if (draft === undefined) return edits.choices.get(region.index);
  const lines = fromTextarea(draft);
  if (sameLines(lines, initialText(region))) return undefined;
  return { type: 'edit', text: lines };
}

/** Every region's override, keyed by index, ready for {@link buildDraft}. */
export function overridesOf(
  alignment: ThreeWayAlignmentDto,
  edits: ThreeWayEdits,
): Map<number, ThreeWayChoiceDto> {
  const map = new Map<number, ThreeWayChoiceDto>();
  for (const region of alignment.regions) {
    const override = overrideFor(region, edits);
    if (override) map.set(region.index, override);
  }
  return map;
}

/**
 * What the middle box shows: the typed buffer if there is one, else the rendered decision.
 *
 * The buffer wins over the decision so the caret never moves under the user's own keys — the
 * textarea is the only place in this dialog whose content is authored rather than referenced.
 */
export function textareaValue(region: ThreeWayRegionDto, edits: ThreeWayEdits): string {
  const draft = edits.drafts.get(region.index);
  if (draft !== undefined) return draft;
  return toTextarea(middleText(region, new Map([[region.index, edits.choices.get(region.index) ?? defaultChoice(region)]])));
}

/** Types into a region's middle box, retiring any button press for that region. */
export function withDraft(region: ThreeWayRegionDto, edits: ThreeWayEdits, text: string): ThreeWayEdits {
  return {
    drafts: new Map(edits.drafts).set(region.index, text),
    choices: without(edits.choices, region.index),
  };
}

/**
 * Presses a region's side button, retiring any typed buffer for that region.
 *
 * A press that matches the engine's starting decision clears the override entirely, so
 * "did the user change this region" stays one question with one answer.
 */
export function withChoice(region: ThreeWayRegionDto, edits: ThreeWayEdits, choice: ThreeWayChoiceDto): ThreeWayEdits {
  const choices = sameLines(choiceText(region, choice), initialText(region))
    ? without(edits.choices, region.index)
    : new Map(edits.choices).set(region.index, choice);
  return { drafts: without(edits.drafts, region.index), choices };
}

/** The text a side button would put in the middle, for the "matches the start" test. */
function choiceText(region: ThreeWayRegionDto, choice: ThreeWayChoiceDto): string[] {
  return middleText(region, new Map([[region.index, choice]]));
}

/** Puts one region back to exactly what the engine handed over. */
export function withReset(region: ThreeWayRegionDto, edits: ThreeWayEdits): ThreeWayEdits {
  return { drafts: without(edits.drafts, region.index), choices: without(edits.choices, region.index) };
}

/**
 * Whether closing throws away a decision.
 *
 * `pending > 0` is *not* enough: a `changed_local` region defaults to `take_local`, and
 * closing a dialog the user only looked at must not ask a question about work they did not
 * do. Only an actual gesture counts.
 */
export function isDirty(edits: ThreeWayEdits): boolean {
  return edits.drafts.size > 0 || edits.choices.size > 0;
}

/* ------------------------------------------------------------------------- *
 * The write
 * ------------------------------------------------------------------------- */

export interface ThreeWayDraft {
  /**
   * The decisions to send, or `null` when there is nothing to stage.
   *
   * `null` rather than an all-`keep_staged` vector because the engine answers that case
   * honestly (`changed: false`), and an enabled button that can produce it would be a
   * second, weaker answer to the same question. The dialog's submit is enabled exactly when
   * this is non-null, so the sentence on the button and the write agree.
   */
  choices: ThreeWayChoiceDto[] | null;
  /**
   * Regions whose decision differs from what the index already holds — the honest version of
   * a checkbox state, and the number the footer and the toast both read.
   */
  pending: number;
}

/**
 * Fold the overrides into the region order the write is addressed by.
 *
 * Position *is* the region index (see `ThreeWayChoiceDto`), so the vector walks `regions` in
 * order — never the override map's own iteration order, which is the order the user clicked.
 * A vector built that way would address the wrong regions while being exactly as long as the
 * partition, which is the one corruption the engine's region-count check cannot see.
 */
export function buildDraft(
  alignment: ThreeWayAlignmentDto,
  overrides: ReadonlyMap<number, ThreeWayChoiceDto>,
): ThreeWayDraft {
  const choices: ThreeWayChoiceDto[] = [];
  let pending = 0;
  for (const region of alignment.regions) {
    const choice = choiceOf(region, overrides);
    choices.push(choice);
    if (contributes(region, choice)) pending += 1;
  }
  return { choices: pending === 0 ? null : choices, pending };
}

/**
 * The regions the dialog renders, in file order.
 *
 * `stable` regions are hidden by default: they are the unchanged majority of a large file,
 * and they separate the decisions from each other, so showing them by default would make the
 * user scroll past the whole file to reach the two places that matter. The toggle is the
 * answer for the case where the surrounding lines *are* the context being asked about.
 *
 * With the toggle off the length equals the engine's `actionable` count (both exclude exactly
 * `stable`), which is what lets the toolbar state "N regions differ" honestly in both modes
 * without a second count.
 */
export function visibleRegions(
  alignment: ThreeWayAlignmentDto,
  showUnchanged: boolean,
): ThreeWayRegionDto[] {
  return showUnchanged
    ? alignment.regions
    : alignment.regions.filter((region) => region.kind !== 'stable');
}
