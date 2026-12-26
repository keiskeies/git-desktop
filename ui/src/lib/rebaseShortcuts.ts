/**
 * Pure todo builders and availability gates for the Log commit menu's
 * right-click shortcuts: Squash Commits, Fixup, and Squash Into.
 *
 * No React and no antd here: the pane only renders what these functions return.
 * Every produced todo is passed through the same rules as InteractiveRebaseDialog
 * so a shortcut can never send a list the dialog would refuse to send.
 */
import type { CommitDto, RebaseAction, RebaseEntryDto } from '../api/types';

/** One-line reasons are i18n keys; the pane turns them into literal `t(...)` calls. */
export type ShortcutResult =
  | { ok: true; upstream: string; entries: RebaseEntryDto[] }
  | { ok: false; errorKey: string };

/** The view state that decides whether the new verbs may run right now. */
export interface ShortcutState {
  opsBlocked: boolean;
  protectedBranch: boolean;
  hasMore: boolean;
  /** Only the default committer-time order proves the rows are a contiguous range. */
  logSort: string;
  firstParent: boolean;
  noMerges: boolean;
  filterActive: boolean;
  /** The selection is pinned to explicit branches instead of following HEAD. */
  branchScoped: boolean;
  detached: boolean;
}

export const DEFAULT_SHORTCUT_LOG_SORT = 'committer_time';

function fail(errorKey: string): ShortcutResult {
  return { ok: false, errorKey };
}

function entry(commit: CommitDto, action: RebaseAction): RebaseEntryDto {
  return { id: commit.id, action, summary: commit.summary };
}

/** Same rules as InteractiveRebaseDialog.validateRebaseEntries (oldest first). */
export function validateShortcutEntries(entries: RebaseEntryDto[]): string | null {
  if (entries.length === 0) return 'rebase.errEmpty';
  if (!entries.some((row) => row.action !== 'drop')) return 'rebase.errNoKept';
  let kept = false;
  for (let index = 0; index < entries.length; index += 1) {
    const action = entries[index].action;
    if (action === 'squash' || action === 'fixup') {
      if (index === 0) return 'rebase.errLeadingSquash';
      if (!kept) return 'rebase.errNoPrevious';
    } else if (action !== 'drop') {
      kept = true;
    }
  }
  return null;
}

function isMerge(commit: CommitDto): boolean {
  return commit.parents.length > 1;
}

function firstParent(commit: CommitDto | undefined): string | null {
  return commit && commit.parents.length > 0 ? commit.parents[0] : null;
}

function byId(commits: CommitDto[]): Map<string, CommitDto> {
  const map = new Map<string, CommitDto>();
  for (const commit of commits) map.set(commit.id, commit);
  return map;
}

/**
 * Squash Commits: the oldest selected commit is kept with `pick`; every newer
 * selected commit is folded into it with `squash`. The selected commits must be
 * a contiguous first-parent chain (each newer row's first parent is the next
 * older selected row), oldest first.
 */
export function buildSquashCommits(commits: CommitDto[], selected: CommitDto[]): ShortcutResult {
  if (selected.length < 2) return fail('rebase.hintSelectTwo');
  const known = byId(commits);
  const ordered = [...selected];
  for (let index = 0; index < ordered.length; index += 1) {
    if (!known.has(ordered[index].id)) return fail('rebase.hintContiguous');
    if (isMerge(ordered[index])) return fail('rebase.hintMerge');
    if (index > 0) {
      if (firstParent(ordered[index]) !== ordered[index - 1].id) return fail('rebase.hintContiguous');
    }
  }
  const oldest = ordered[0];
  const upstream = firstParent(oldest);
  if (!upstream) return fail('rebase.rootCommit');
  const entries = ordered.map((commit, index) => entry(commit, index === 0 ? 'pick' : 'squash'));
  const invalid = validateShortcutEntries(entries);
  return invalid ? fail(invalid) : { ok: true, upstream, entries };
}

/**
 * Fixup: fold the selected commit into its first parent. The parent is picked
 * and the selected commit's message is discarded by git; the upstream is the
 * parent's first parent (the parent itself is rewritten as the pick boundary).
 */
export function buildFixup(commits: CommitDto[], commit: CommitDto): ShortcutResult {
  const known = byId(commits);
  if (!known.has(commit.id)) return fail('rebase.hintContiguous');
  if (isMerge(commit)) return fail('rebase.hintMerge');
  const parentId = firstParent(commit);
  if (!parentId) return fail('rebase.rootCommit');
  const parent = known.get(parentId);
  if (!parent) return fail('rebase.hintParentMissing');
  if (isMerge(parent)) return fail('rebase.hintMerge');
  const upstream = firstParent(parent);
  if (!upstream) return fail('rebase.rootCommit');
  const entries: RebaseEntryDto[] = [entry(parent, 'pick'), entry(commit, 'fixup')];
  const invalid = validateShortcutEntries(entries);
  return invalid ? fail(invalid) : { ok: true, upstream, entries };
}

/**
 * Loaded first-parent ancestors of `sourceId`, oldest first: the possible
 * Squash Into targets. The source itself is never a target.
 */
export function squashIntoCandidates(commits: CommitDto[], sourceId: string): CommitDto[] {
  const known = byId(commits);
  const source = known.get(sourceId);
  if (!source) return [];
  const candidates: CommitDto[] = [];
  const seen = new Set<string>([sourceId]);
  let cursor = firstParent(source);
  while (cursor) {
    if (seen.has(cursor)) break;
    seen.add(cursor);
    const commit = known.get(cursor);
    if (!commit) break;
    if (isMerge(commit)) break;
    candidates.push(commit);
    cursor = firstParent(commit);
  }
  return candidates.reverse();
}

/**
 * Squash Into: `sourceId` is folded into the older `targetId`. Every commit on
 * the first-parent path from target (inclusive) to source (exclusive) is picked;
 * the source is squashed. A target that is not a strict first-parent ancestor is
 * rejected. The upstream is the target's first parent; a root target is rejected
 * because there is nothing before it to start the rebase from.
 */
export function buildSquashInto(commits: CommitDto[], sourceId: string, targetId: string): ShortcutResult {
  const known = byId(commits);
  const source = known.get(sourceId);
  if (!source) return fail('rebase.hintContiguous');
  if (isMerge(source)) return fail('rebase.hintMerge');
  if (sourceId === targetId) return fail('rebase.errLeadingSquash');
  const path: CommitDto[] = [];
  const seen = new Set<string>();
  let cursor: string | null = firstParent(source);
  let found = false;
  while (cursor) {
    if (seen.has(cursor)) break;
    seen.add(cursor);
    const commit = known.get(cursor);
    if (!commit) break;
    if (isMerge(commit)) return fail('rebase.hintMerge');
    path.push(commit);
    if (commit.id === targetId) {
      found = true;
      break;
    }
    cursor = firstParent(commit);
  }
  if (!found) return fail('rebase.errLeadingSquash');
  path.reverse(); // target ... source parent, oldest first
  const target = path[0];
  const upstream = firstParent(target);
  if (!upstream) return fail('rebase.rootCommit');
  const entries = path.map((commit) => entry(commit, 'pick')).concat(entry(source, 'squash'));
  const invalid = validateShortcutEntries(entries);
  return invalid ? fail(invalid) : { ok: true, upstream, entries };
}

/**
 * One-line disabled reason for the three verbs, in the menu's existing
 * precedence (operation lock first, then branch protection). `null` means the
 * loaded view is trustworthy enough to run a shortcut on.
 */
export function shortcutBlockReason(state: ShortcutState): string | null {
  if (state.opsBlocked) return 'conflict.blocksCommit';
  if (state.protectedBranch) return 'log.protectedBranchHint';
  if (state.hasMore) return 'rebase.hintTruncated';
  if (state.detached || state.branchScoped) return 'rebase.hintCurrentBranch';
  if (state.firstParent || state.noMerges) return 'rebase.hintFiltered';
  if (state.logSort !== DEFAULT_SHORTCUT_LOG_SORT) return 'rebase.hintFiltered';
  if (state.filterActive) return 'rebase.hintFiltered';
  return null;
}

/** True when the rows are ordered oldest-first and adjacent via first parents. */
export function isContiguousChain(commitsOldestToNewest: CommitDto[]): boolean {
  for (let index = 0; index < commitsOldestToNewest.length - 1; index += 1) {
    if (firstParent(commitsOldestToNewest[index + 1]) !== commitsOldestToNewest[index].id) return false;
  }
  return commitsOldestToNewest.length > 0;
}
