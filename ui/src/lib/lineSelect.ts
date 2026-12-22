import type { DiffRow } from './diffLayout';

/**
 * Pure model for the diff's line-level selection (DESIGN.md 2.9.1 行选择
 * 「点击行号槽选行；Shift 连选；Ctrl 多段」, list convention DESIGN.md 2.8
 * 「列表支持多选（Shift/Ctrl）与键盘导航」). Components only wire events into
 * `selectLine` and read the returned set; every interaction decision — which
 * click replaces what, which keys are still valid, how the anchor moves —
 * lives here so it is unit-testable without a DOM (same posture as
 * lib/hoverStage.ts).
 *
 * THE CORE INVARIANT, load-bearing for the stale-selection fix: a selection
 * key is a PROXY FOR CONTENT POSITION, not the content itself. Line numbers
 * are re-derived on every diff re-read (external file edit, whitespace/context
 * change, the refreshNonce bump after a partial stage), so after any re-read
 * every surviving key must be re-validated against the CURRENT selectable-line
 * sequence before it may address an index write. `pruneSelection` is that
 * re-validation and the only implementation of it — `selectLine` runs it on
 * every click, `stageSelectedLines` runs it before every dispatch. The engine
 * mirrors the same guard as its last line of defence (core session.rs
 * `projection_error` → `stage.stale_selection`), but a refusal after the write
 * raced the re-read is worse for the user than never dispatching, so the UI
 * checks first.
 */

/** One selectable diff line. Structurally identical to chunkSplit's
 *  `StageLineRef` (and to the generated `StageLineDto`), so a selection key
 *  converts into a write operand without a translation layer. */
export interface LineRef {
  side: 'left' | 'right';
  line: number;
}

/**
 * Normalized click/keyboard intent. `additive` folds Ctrl and Cmd together
 * (DESIGN.md 2.12.1 pins macOS Ctrl+Click/Cmd as the modifier click; the views
 * normalize via `modifiersFromEvent` so this module never reads the platform).
 * `shift && additive` is deliberately handled as plain Shift: a
 * "extend-and-replace-only-the-last-segment" third semantics would be
 * unpredictable for users (brief §2 product decision).
 */
export interface LineModifiers {
  shift: boolean;
  additive: boolean;
}

/**
 * The anchor bookkeeping `selectLine` threads through clicks, shaped as ONE
 * value so a component can keep it in a single `useState` — two separate
 * states (anchor, last range) would be read and written independently in the
 * click handler and could tear.
 *
 * - `anchor`: the line the next Shift extends FROM (plain/Ctrl clicks move
 *   it, Shift keeps it). `null` before the first click or after a reset.
 * - `lastRange`: the keys the PREVIOUS Shift produced. The next Shift removes
 *   exactly these before adding its own range — that is what makes Shift
 *   dragging replace its own segment instead of accumulating garbage, while
 *   Ctrl-added segments outside the old range survive untouched.
 */
export interface LineSelectState {
  anchor: LineRef | null;
  lastRange: string[];
}

/** Keys plus anchor state — the one object DiffArea holds in state, so the
 *  visible selection and the anchor can never disagree. */
export interface LineSelection {
  keys: Set<string>;
  state: LineSelectState;
}

/** Fresh empty selection. A factory, not a shared constant: the state is
 *  handed to `useState` and then replaced wholesale, and a module-level
 *  `Set`/array could be mutated by a careless consumer. */
export function emptyLineSelection(): LineSelection {
  return { keys: new Set(), state: { anchor: null, lastRange: [] } };
}

/**
 * The selection-key shape, documented on `DiffViewProps.selectedLines` and
 * sent verbatim to the engine (`split_selection` consumes the same
 * `${side}:${line}` pairs). Every producer and consumer of keys goes through
 * `lineKey`/`parseLineKey` so the shape has one owner.
 */
export function lineKey(ref: LineRef): string {
  return `${ref.side}:${ref.line}`;
}

/**
 * Inverse of `lineKey`; `null` for anything else. Returning null instead of
 * throwing is what lets `pruneSelection` drop legacy/foreign keys rather than
 * let one crash a staging dispatch (brief §2: 持久化/历史遗留键不能把写入拖崩).
 * The grammar is strict on purpose: exactly one colon, side ∈ {left,right},
 * all-digit non-negative line — `'left:03'`-style variants re-canonicalize
 * through the parse, `'left:1:2'` or `'middle:3'` do not.
 */
export function parseLineKey(key: string): LineRef | null {
  const colon = key.indexOf(':');
  if (colon < 0) return null;
  const side = key.slice(0, colon);
  if (side !== 'left' && side !== 'right') return null;
  const raw = key.slice(colon + 1);
  if (!/^\d+$/.test(raw)) return null;
  const line = Number(raw);
  if (!Number.isSafeInteger(line)) return null;
  return { side, line };
}

/**
 * The ONE criterion for "this gutter cell addresses a selectable line",
 * extracted from SideBySideView's per-side status test so the views' click
 * affordance, DiffArea's ordered selectable sequence and this module's range
 * math can never disagree:
 *
 * - left side: only `removed` lines are selectable — the engine's line writes
 *   read OLD-file numbers on the left half (core session.rs `split_selection`:
 *   Left → HEAD/old line set).
 * - right side: only `added` lines — new-file numbers on the right half.
 * - `context` lines are byte-identical on both sides, so there is no write a
 *   selection could address; padding cells (line null) carry no number.
 *
 * The same rule is what `hoverStage.lastSelectedRow` and
 * `chunkSplit.splitChunkRuns` encode in their own loops; a future change here
 * must keep those two consistent (both are unit-tested against it).
 */
export function isSelectableLine(
  side: 'left' | 'right',
  status: string | null | undefined,
  line: number | null | undefined,
): boolean {
  if (line === null || line === undefined) return false;
  return side === 'left' ? status === 'removed' : status === 'added';
}

/**
 * The ordered selectable-line sequence of the current aligned diff: in row
 * order, and within one row the removed (left) line before its paired added
 * (right) line — the same iteration `chunkSplit.splitChunkRuns` uses, which
 * mirrors the engine's reconstruction order. Shift ranges are intervals of
 * THIS sequence (per side), never intervals of line numbers: between two
 * selectable line numbers a hunk may carry context lines that are not
 * selectable, and a number interval would "select" rows the screen never
 * offers (brief §2).
 */
export function selectableLineRefs(rows: readonly DiffRow[]): LineRef[] {
  const refs: LineRef[] = [];
  for (const row of rows) {
    const left = row.left;
    if (left && isSelectableLine('left', left.status, left.line)) {
      refs.push({ side: 'left', line: left.line as number });
    }
    const right = row.right;
    if (right && isSelectableLine('right', right.status, right.line)) {
      refs.push({ side: 'right', line: right.line as number });
    }
  }
  return refs;
}

/**
 * Intersect a selection with the current selectable sequence, reporting how
 * many keys were dropped. A key is dropped when it is unparseable (foreign /
 * legacy / hand-edited) or names a line no longer selectable — either way it
 * addresses no writable line any more, and `dropped` is what lets the UI say
 * "N lines left the selection" instead of silently pretending they were
 * written. Keys that parse are re-canonicalized through `lineKey`, so the
 * returned set only ever contains keys this module produced.
 */
export function pruneSelection(
  ordered: readonly LineRef[],
  current: ReadonlySet<string>,
): { keys: Set<string>; dropped: number } {
  const valid = new Set<string>();
  for (const ref of ordered) valid.add(lineKey(ref));
  const keys = new Set<string>();
  let dropped = 0;
  for (const key of current) {
    const ref = parseLineKey(key);
    if (ref === null) {
      dropped += 1;
      continue;
    }
    const canonical = lineKey(ref);
    if (valid.has(canonical)) keys.add(canonical);
    else dropped += 1;
  }
  return { keys, dropped };
}

/**
 * Normalize a React mouse or keyboard event to `LineModifiers`. Lives here
 * (not in each view) so "Ctrl and Cmd mean the same" is stated once; tests
 * pin the contract on the normalized form, and the pure selection logic never
 * inspects the platform (brief §7.6).
 */
export function modifiersFromEvent(event: {
  shiftKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
}): LineModifiers {
  return { shift: event.shiftKey, additive: event.ctrlKey || event.metaKey };
}

export interface SelectLineInput {
  /** Current ordered selectable sequence (both sides interleaved). */
  ordered: readonly LineRef[];
  /** Keys selected so far; treated as immutable, may contain stale keys. */
  current: ReadonlySet<string>;
  /** Anchor/last-range state from the previous click or reset. */
  state: LineSelectState;
  /** The line the user just addressed. */
  target: LineRef;
  modifiers: LineModifiers;
}

/**
 * Apply one click/keyboard activation to the selection. Always returns FRESH
 * objects (React state needs reference changes) and never mutates the inputs.
 *
 * Semantics (brief §2, product decisions recorded there and re-stated with
 * their reasoning):
 * - plain click: toggle the target, target becomes the anchor.
 * - Ctrl/Cmd click: same toggling (it is a plain click that also re-anchors);
 *   the previous Shift range is no longer "replaceable" — the anchor moved, so
 *   the old segment became a manual segment and the next Shift starts fresh.
 * - Shift click: with an anchor on the SAME side and both anchor and target in
 *   the sequence, take the interval between them IN THE SELECTABLE SEQUENCE,
 *   drop the previous range's keys, add the new ones; the anchor stays.
 *   Cross-side Shift has no visual interval at all — left and right numbers are
 *   two independent axes (brief §2) — so it degrades to a plain click and
 *   re-anchors. A null anchor, or an anchor/target the current sequence no
 *   longer contains (the diff was re-read under us), degrades the same way:
 *   degrading is total, never a silent partial wipe of the selection.
 * - Ctrl+Shift: handled as Shift (one less semantics to predict, see
 *   LineModifiers).
 */
export function selectLine(input: SelectLineInput): LineSelection {
  const { ordered, current, state, target, modifiers } = input;
  // One shared validity criterion with the dispatch path: keys the current
  // sequence no longer contains are dropped here too, so a stale key cannot
  // be dragged through one more range extension into a dispatch.
  const pruned = pruneSelection(ordered, current).keys;

  if (modifiers.shift && state.anchor !== null && targetIn(ordered, target)) {
    const anchor = state.anchor;
    const anchorIndex = indexOf(ordered, anchor);
    const targetIndex = indexOf(ordered, target);
    if (anchorIndex !== -1 && targetIndex !== -1 && anchor.side === target.side) {
      const lo = Math.min(anchorIndex, targetIndex);
      const hi = Math.max(anchorIndex, targetIndex);
      // Same-side interval: the window over the interleaved sequence may hold
      // the other side's lines; they are not part of this axis's range.
      const rangeKeys: string[] = [];
      for (let i = lo; i <= hi; i += 1) {
        const ref = ordered[i];
        if (ref.side === anchor.side) rangeKeys.push(lineKey(ref));
      }
      const keys = new Set(pruned);
      for (const key of state.lastRange) keys.delete(key);
      for (const key of rangeKeys) keys.add(key);
      return { keys, state: { anchor, lastRange: rangeKeys } };
    }
  }

  const keys = new Set(pruned);
  const key = lineKey(target);
  if (keys.has(key)) keys.delete(key);
  else keys.add(key);
  return { keys, state: { anchor: target, lastRange: [] } };
}

function targetIn(ordered: readonly LineRef[], ref: LineRef): boolean {
  return indexOf(ordered, ref) !== -1;
}

function indexOf(ordered: readonly LineRef[], ref: LineRef): number {
  for (let i = 0; i < ordered.length; i += 1) {
    const candidate = ordered[i];
    if (candidate.side === ref.side && candidate.line === ref.line) return i;
  }
  return -1;
}
