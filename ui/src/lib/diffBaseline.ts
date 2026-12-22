import type { BranchTreeDto, DiffBaseDto, DiffBaseline } from '../api/types';
import { shortHash } from './format';

/**
 * Everything the Diff header's comparison baseline (DESIGN.md 2.3 「右侧
 * `Current version` 决定对比基」) needs to decide that is not rendering.
 *
 * The scope of this module is deliberate: which targets the picker offers, what
 * one of those targets means as a revspec, whether a persisted field may be
 * trusted, and what the bar is allowed to say. All four are decisions a menu, a
 * store and a header would otherwise each re-derive — and a header that derives
 * its own label is exactly how DESIGN.md 4.12's claim-vs-content bug class
 * starts: the bar naming HEAD while the content came from a tag.
 *
 * The *answer* half of the fact is not here, and never will be: which baseline a
 * diff was actually produced against is what `FileDiffDto.base` reports from the
 * engine. This module only describes the request side and the reading aids that
 * hang off it.
 */

/**
 * The baseline a freshly opened worktree tab compares against.
 *
 * Not an invention of this module: it is the engine's own default
 * (`DiffBaselineDto::default()` = `Head`, core/src/api), and the change list's
 * rows are computed from the HEAD↔worktree pair, so the picker's default and the
 * number on the row the user clicked are the same comparison. Kept as one
 * exported value rather than re-literalised at each call site so the fallback
 * cannot drift from the engine's default without one line changing here.
 */
export const DEFAULT_BASELINE: DiffBaseline = { type: 'head' };

/** The two structural baselines, both addressed by tag rather than by spec. */
export function isStructuralBaseline(
  baseline: DiffBaseline,
): baseline is Extract<DiffBaseline, { type: 'head' | 'index' }> {
  return baseline.type === 'head' || baseline.type === 'index';
}

/**
 * Whether two baselines address the same comparison.
 *
 * Written out rather than `JSON.stringify`-compared because key order is not a
 * fact about the value: a revspec restored from storage and one built by the
 * picker are the same read whatever order their fields happen to be in.
 */
export function sameBaseline(a: DiffBaseline, b: DiffBaseline): boolean {
  if (a.type !== b.type) return false;
  if (a.type === 'revspec' && b.type === 'revspec') return a.spec === b.spec;
  return true;
}

/**
 * Validate one persisted `base` field. Storage outlives downgrades and can be
 * hand-edited, so an unusable value is reported rather than repaired: a tab that
 * silently falls back to HEAD would show one comparison under a label naming
 * another, which is the failure mode this whole feature exists to avoid.
 *
 * An *absent* field is not this function's business — the caller decides whether
 * "no recorded baseline" means "drop the tab" or "old entry, HEAD was the only
 * baseline that existed then". Both readings are honest; inventing a revspec
 * would not be.
 */
export function isStoredBaseline(value: unknown): value is DiffBaseline {
  if (typeof value !== 'object' || value === null) return false;
  const raw = value as Record<string, unknown>;
  if (raw.type === 'head' || raw.type === 'index') return true;
  if (raw.type === 'revspec') {
    return typeof raw.spec === 'string' && raw.spec.trim().length > 0;
  }
  return false;
}

/**
 * Validate the display-only record of what the user picked. Absent is the normal
 * case (HEAD and the index need no record — their names are locale copy), so the
 * caller accepts `undefined` and this only rejects what cannot be shown.
 */
export function isStoredBaselineLabel(value: unknown): value is string | undefined {
  return value === undefined || (typeof value === 'string' && value.trim().length > 0);
}

/** The identity half of a tab's baseline fields, as the store keeps them. */
export interface BaselineFields {
  baseline: DiffBaseline;
  /** What the user picked (`v1.2`, `origin/main`), display-only. */
  baselineLabel?: string;
}

/**
 * Normalise a pick into the pair the tab stores.
 *
 * The label is dropped for the two structural baselines on purpose. HEAD and the
 * index already have a name in the locale catalog; recording "HEAD" here as well
 * would put two spellings of one baseline on screen, and the day the copy is
 * reworded one of them would be wrong (DESIGN.md 4.12: only the engine's answer
 * and the catalog may name a state). For a revspec the label is the one thing
 * the tag cannot say — which ref the user actually chose.
 */
export function normalizeBaseline(
  baseline: DiffBaseline,
  label?: string | null,
): BaselineFields {
  if (isStructuralBaseline(baseline)) return { baseline };
  const text = label?.trim();
  // A revspec typed into the free-text field has no separate label: the spec is
  // what was picked, so storing it twice would let the two halves disagree.
  if (!text || text === baseline.spec) return { baseline };
  return { baseline, baselineLabel: text };
}

/** One pickable target of the picker's revision sections. */
export interface BaselineOption {
  /** The label shown verbatim: a ref name is data, never translated. */
  name: string;
  /**
   * The spec sent to the engine, spelled so it means what the label says.
   *
   * A bare name would be wrong for two of the three sections: a tag and a remote
   * branch can share a name with a local branch, and `rev-parse` resolves a bare
   * name to the local branch — the label would name the tag while the content
   * came from the branch. `refs/tags/…` and `refs/remotes/…` are the unambiguous
   * spellings, and they also stop a ref named like an option (a branch called
   * `-o`) from reaching git as a flag.
   */
  spec: string;
}

/** One section of the picker's revision list, in menu order. */
export interface BaselineOptionGroup {
  /** Locale key for the section heading; a literal so check-i18n can resolve it. */
  labelKey: string;
  /**
   * The data half of the heading, appended after the translated word.
   *
   * Only the remote sections use it: one section per remote, so the heading is
   * 「Remote: origin」 rather than four identical 「Remote」 headings. A remote name
   * is data, so it is concatenated outside the catalog instead of interpolated
   * into copy that has no placeholder for it (`log.remote` is the word 「远程」,
   * and inventing a `{{name}}` in it would mean a key per remote-bearing string).
   * Render through `baselineGroupHeading`, never at a call site.
   */
  labelValue?: string;
  options: BaselineOption[];
}

/**
 * The heading text for one section.
 *
 * This is the shape the Log's branch menu already uses for the same three
 * sections (`components/log/CommitListPane.tsx`, the `log.local` /
 * `log.remote` / `log.tags` disabled items), so the two menus that list the same
 * refs read the same way. Kept as a function rather than inlined at the menu site
 * because a second consumer of `baselineOptionGroups` — the comparison dialog at
 * DESIGN.md 2.9.4 — must not re-derive the format and get a different menu.
 */
export function baselineGroupHeading(
  group: BaselineOptionGroup,
  translate: (key: string) => string,
): string {
  if (!group.labelValue) return translate(group.labelKey);
  return `${translate(group.labelKey)}: ${group.labelValue}`;
}

/**
 * The revision sections offered by the baseline picker, from the branch tree the
 * Log already loads (`logStore.branchTree`) — no second listing command, so the
 * picker can never show a branch the Log does not.
 *
 * Local branches keep their bare names: that is how users say them, and a local
 * branch wins a name collision anyway, so the bare spec is honest. Empty groups
 * are dropped rather than rendered as a heading with nothing under it, and a
 * still-loading tree yields no groups — the menu then offers HEAD, the index and
 * the free-text field, which is everything except the convenience list.
 */
export function baselineOptionGroups(tree: BranchTreeDto | null): BaselineOptionGroup[] {
  if (!tree) return [];
  const groups: BaselineOptionGroup[] = [];
  const local = tree.local.map((branch) => ({ name: branch.name, spec: branch.name }));
  if (local.length > 0) groups.push({ labelKey: 'log.local', options: local });
  // One item per remote group: the remote name is the heading, so a repository
  // with four remotes gets four sections rather than one flat list of qualified
  // names the user has to parse.
  for (const group of tree.remotes) {
    if (group.branches.length === 0) continue;
    groups.push({
      labelKey: 'log.remote',
      labelValue: group.remote,
      options: group.branches.map((branch) => ({
        // `BranchDto.name` for a remote branch is the ref with `refs/remotes/`
        // AND the remote name stripped (`core/src/app/branchtree.rs`: strip the
        // prefix, then `split_once('/')`), so `origin/main` arrives as `main`
        // under the `origin` group. The bare name is therefore unusable both
        // ways: `refs/remotes/main` resolves to nothing, and the header button
        // would print `main` for a comparison against a remote branch — a name
        // indistinguishable from the local branch of the same name, which is the
        // exact confusion `spec` exists to prevent. The label is qualified from
        // `group.remote` (the Log's own branch menu qualifies the same rows for
        // the same reason), and this reconstruction is exact even for a remote
        // whose own name contains a slash, because the engine stripped at the
        // first slash and this appends at the end.
        name: `${group.remote}/${branch.name}`,
        spec: `refs/remotes/${group.remote}/${branch.name}`,
      })),
    });
  }
  const tags = tree.tags.map((tag) => ({ name: tag.name, spec: `refs/tags/${tag.name}` }));
  if (tags.length > 0) groups.push({ labelKey: 'log.tags', options: tags });
  return groups;
}

/** A picked option's spec: the revspec carries it verbatim, nothing to map. */
export function revisionOptionToBaseline(option: BaselineOption): DiffBaseline {
  return { type: 'revspec', spec: option.spec };
}

/** The half-lines of the header's baseline button, decided without rendering. */
export interface BaselineHeading {
  /** Locale key whose copy names the baseline. Absent when `text` carries it. */
  labelKey?: string;
  /**
   * A ref name — data the user typed or picked, never translated (DESIGN.md 4.12:
   * a name git accepts is not a message). Set instead of `labelKey` for a revision
   * baseline, whose name is exactly what was asked for.
   */
  text?: string;
  /** Short hash of the object the ENGINE resolved, absent when there is none. */
  hash?: string;
  /** Reading aid for a state with no name of its own; shown beside the button. */
  noteKey?: string;
}

/**
 * What the baseline button may print, given what was asked AND what was answered.
 *
 * The reported answer wins over the stored request wherever they disagree, because
 * the button is a claim about the content on screen (DESIGN.md 4.12). Two cases make
 * the ordering necessary rather than defensive:
 * - A re-aim is in flight (`loading`, previous answer still on screen): the bar
 *   keeps naming the pair the visible bytes came from. Printing the freshly
 *   requested ref would be the claim-before-content bug this rule exists to stop.
 * - HEAD moved between the read and the snapshot: the content is still the old
 *   comparison, so the hash printed is the one the answer carries and the note says
 *   HEAD has since moved. A bar that printed `snapshot.head` here would name a
 *   commit whose content is not on screen.
 *
 * Two states deliberately get no note here:
 * - The default HEAD ↔ worktree pair is what every other surface of this app shows,
 *   so a sentence explaining it is noise in a 32px bar whose subject is the path;
 *   a button reading 「HEAD」 is the whole story. The note therefore appears for the
 *   states that DO need explaining, which is why it is returned per arm rather than
 *   composed at the call site.
 * - A baseline that cannot be resolved gets no note either, because the read fails
 *   and the content area already prints the engine's own sentence for it
 *   (`compare.unknown_revision`). A second, weaker copy of that fact in the bar
 *   would be two wordings for one failure — the exact disagreement DESIGN.md 4.12
 *   is written to prevent. The spec stays as the label: it is what the tab is aimed
 *   at, and the menu that can re-aim the tab is one click away.
 *
 * An index baseline also has no hash: the engine answers `None` because an index is
 * not an object with an id (`baseline_pair` in core/src/app/session.rs), so any hash
 * would be fabricated. Its note is the pair actually on screen, which is the
 * *unstaged* half — see the locale comment on `diff.baselineIndexNote`.
 */
export function baselineHeading(args: {
  stored: DiffBaseline;
  label?: string | null;
  reported?: DiffBaseDto | null;
  headOid?: string | null;
}): BaselineHeading {
  const { stored, label, reported, headOid } = args;
  const aim = reported?.baseline ?? stored;
  if (aim.type === 'index') {
    return { labelKey: 'diff.baselineIndex', noteKey: 'diff.baselineIndexNote' };
  }
  if (aim.type === 'head') {
    const resolved = reported?.resolvedOid;
    if (!resolved) {
      // An unborn HEAD is a state, not a failure: the engine answers with no id
      // because there is no commit to name, and the diff itself still renders.
      return { labelKey: 'commit.head', noteKey: 'diff.baselineUnborn' };
    }
    // HEAD moved between the read and the snapshot: the content on screen is still
    // the old comparison, so the hash printed is the one the answer carries and the
    // note says HEAD has since moved. A bar that printed `snapshot.head` here would
    // name a commit whose content is not on screen.
    const moved = Boolean(headOid && headOid !== resolved);
    return moved
      ? { labelKey: 'commit.head', hash: shortHash(resolved), noteKey: 'diff.baselineMoved' }
      : { labelKey: 'commit.head', hash: shortHash(resolved) };
  }
  const named = label?.trim() || aim.spec;
  const resolved = reported?.resolvedOid;
  // The note appears only once there is an answer to describe. Before the read
  // lands, or when the spec resolves to nothing, the note would state a pair that
  // is not on screen — and in the failure case the content area already prints the
  // engine's own sentence, which the bar must not compete with (DESIGN.md 4.12).
  return resolved
    ? { text: named, hash: shortHash(resolved), noteKey: 'diff.baselineRevisionNote' }
    : { text: named };
}

