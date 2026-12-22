import type { DiffTab } from '../store/diffStore';

/**
 * What the commit details pane needs to ask "is one of my rows the diff the user
 * is currently reading?" (DESIGN.md 2.4.3 提交详情). Passed as one query object
 * rather than four arguments so the caller cannot hand in a commit id from one
 * place and a repository id from another.
 */
export interface ActiveDiffQuery {
  tabs: DiffTab[];
  activeTabId: string | null;
  repoId: string;
  commitId: string;
}

/**
 * The path of `commitId`'s diff that is currently on screen, or `null`.
 *
 * Every mismatch returns `null` instead of falling back to "some tab of this
 * commit" or "a tab with this path": the row highlight claims 「你正在看这一行」,
 * and a highlight on a different commit — or the same path in another
 * repository, which is a real case because the same content-addressed commit can
 * be reached through two clones — would tell the user they are looking at
 * something they are not. A missing highlight is merely a missing hint; a wrong
 * one is a false statement about what the pane beside it is showing.
 *
 * `repoId` is checked even though `commitId` is content-addressed: two clones
 * share hashes, and the details pane only describes the active repository, so a
 * tab opened for the other one must not light up a row here.
 */
export function activeCommitDiffPath({
  tabs,
  activeTabId,
  repoId,
  commitId,
}: ActiveDiffQuery): string | null {
  if (activeTabId === null) return null;
  const tab = tabs.find((candidate) => candidate.id === activeTabId);
  if (!tab) return null;
  // Only the commit scope has a commit id to compare: a worktree or staged tab
  // carries no revision, so it can never be "this commit's file".
  if (tab.kind !== 'commit') return null;
  if (tab.repoId !== repoId || tab.commitId !== commitId) return null;
  return tab.path;
}
