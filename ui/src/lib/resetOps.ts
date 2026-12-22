import type { ChangeDto, ResetMode } from '../api/types';
import { DISCARD_PATHS_NAMED, joinPaths, localeOf, type Translate } from './editGuard';

/**
 * The one copy builder behind every "reset the branch to this commit" dialog.
 *
 * Both reset surfaces — the commit-list context menu and the reflog dialog — used
 * to hand-copy the same `modal.confirm` template, and the copy had already begun
 * to drift: one sentence existed twice (`log.resetHardWarn` and
 * `reflog.resetHardWarn`, byte-identical strings in two namespaces) while the
 * harder facts stayed unsaid. D32 is the drift class this file exists to kill:
 * the dialog's words are now computed in exactly one place, and each surface
 * contributes only its own title (the two titles genuinely differ — "to this
 * commit" vs "to this entry" is a real distinction, so it stays a parameter).
 *
 * Why the confirmation names files at all: the engine will not refuse a hard
 * reset, so the disclosure of what is at stake lives here. Measured against git
 * 2.56.0.windows.2 in `.tmp/r84-resetfacts.log`:
 *
 * - R1 — an unstaged tracked modification is destroyed by `git reset --hard`,
 *   exit code 0, no warning from git itself.
 * - R2 — a staged new file is destroyed outright: after the reset `git ls-files`
 *   no longer lists it and no ref references its blob, so even git's own recovery
 *   lanes cannot name where it went.
 * - R9 — a staged-only modification is destroyed the same way.
 * - R3 — an untracked file survives the reset untouched (`?? untracked.txt` was
 *   still on disk afterwards). This is why the naming set excludes
 *   `kind === 'untracked'`: promising the loss of a file git will leave alone
 *   would make the dialog lie, and a lying loss-disclosure dialog trains the user
 *   to distrust the losses it *does* name.
 * - R7 — `git reset --keep` with dirty files is refused by git itself
 *   (`error: Entry 'a.txt' not uptodate. Cannot merge.`, exit code 128), so the
 *   keep arm has nothing to disclose before the fact and gets no at-risk sentence.
 *
 * Pure by construction — no React, no store, `t` injected — following
 * `resolveByRemovalConfirmCopy` (`lib/conflictOps.ts`) and
 * `stashRenameConfirmCopy` (`lib/stashOps.ts`).
 *
 * 更正（第 90 轮）：上文「the engine will not refuse a hard reset」自第 90 轮起
 * 不再成立。引擎新增了 `RepoSession::hard_reset_allows_dirty_work`（见
 * `core/src/app/session.rs` 与 `.tmp/r93-resetguard/probe.log` A2/A3/A9）：未带
 * `ack` 的硬重置在检测到未提交的已跟踪改动（含冲突行，不含 untracked，与本文件
 * `hardResetRiskPaths` 同一谓词）时以 `reset.hard_drops_work` 拒绝。本文件的
 * 确认文案因此从「唯一的防线」降级为「第二道防线」，但一句都不删——引擎拒绝
 * 走的是 `reset.hard_drops_work` 文案（说完就停），而这里在按下 OK 之前就点名
 * 文件，用户体验路径不变；两个调用点（CommitListPane / ReflogDialog）只在
 * `onOk` 里把 `ack` 置 true，即「OK 就是 acknowledgement」的 `confirmRebaseStep`
 * 姿势。
 */

/** The mode-name catalog keys, shared by every menu row and dialog sentence. */
export const RESET_MODE_LABEL: Record<ResetMode, string> = {
  soft: 'context.resetSoft',
  mixed: 'context.resetMixed',
  hard: 'context.resetHard',
  keep: 'context.resetKeep',
};

/** Which surface is asking — the only copy the two reset dialogs must not share. */
export type ResetSurface = 'log' | 'reflog';

/** What the dialog needs decided before it opens; every field is a fact, not prose. */
export interface ResetConfirmFacts {
  surface: ResetSurface;
  mode: ResetMode;
  /** Short hash already cut by the caller's `shortHash` — the builder does not size hashes. */
  hash: string;
  /** The active snapshot's changes list, unfiltered; the builder applies the R3 rule itself. */
  changes: readonly ChangeDto[];
}

/** The `modal.confirm` fields the surfaces spread; `onOk` stays with the dispatcher. */
export interface ResetConfirmCopy {
  title: string;
  content: string;
  okText: string;
  cancelText: string;
  /** Loss and no engine-side refusal: only hard styles the button dangerous. */
  okButtonProps: { danger: boolean };
}

/**
 * Which paths a reset in `mode` would destroy uncommitted work in.
 *
 * Empty for every mode but hard. Soft and mixed leave the worktree alone; keep
 * is refused by git itself when the worktree is dirty (R7), so there is no
 * before-the-fact loss to name. Within hard, every non-untracked kind is in the
 * set — modified, added, deleted, renamed, type-changed, conflict rows alike —
 * because R1, R2 and R9 measured destruction across unstaged and staged
 * tracked changes without discrimination, and R2's "no ref references the blob"
 * result says "it is staged" buys no safety. `untracked` is the one excluded
 * kind: R3 measured it surviving.
 */
export function hardResetRiskPaths(mode: ResetMode, changes: readonly ChangeDto[]): string[] {
  if (mode !== 'hard') return [];
  return changes.filter((change) => change.kind !== 'untracked').map((change) => change.path);
}

/**
 * The at-risk sentence: one path rides the `{{path}}` body, several ride the
 * `{{paths}}` list, and the list is cut to {@link DISCARD_PATHS_NAMED} with the
 * remainder counted — the same named-window discipline as
 * `resolveByRemovalConfirmCopy`, for the same reason: a confirm dialog does not
 * scroll, so past the fifth name the count is the only honest signal left.
 */
function atRiskSentence(t: Translate, risky: readonly string[]): string {
  const single = risky.length === 1 ? risky[0] : undefined;
  if (single !== undefined) {
    return t('log.resetAtRiskOne', { path: single });
  }
  const named = risky.slice(0, DISCARD_PATHS_NAMED);
  const rest = risky.length - named.length;
  const listed =
    rest > 0
      ? joinPaths(named, localeOf(t)) + ' ' + t('log.resetAtRiskMore', { count: rest })
      : joinPaths(named, localeOf(t));
  return t('log.resetAtRiskMany', { count: risky.length, paths: listed });
}

/**
 * Build the whole confirm body for one reset request.
 *
 * A hard reset discloses loss through exactly one of two sentences, never both:
 * the at-risk sentence when the snapshot names concrete tracked paths at risk
 * ({@link hardResetRiskPaths} — the predicate the module docblock measures), and
 * the general warning when it does not. Stacking both would say 「cannot be
 * recovered」 twice for one decision, and the named sentence already carries the
 * general sentence's whole claim with names attached. The general warning stays
 * for a hard reset over a clean snapshot because the snapshot is a read that can
 * lag the worktree — "nothing to disclose" is a claim about the moment of the
 * click, not about the moment git runs.
 */
export function resetConfirmCopy(t: Translate, facts: ResetConfirmFacts): ResetConfirmCopy {
  const risky = hardResetRiskPaths(facts.mode, facts.changes);
  const notice =
    risky.length > 0 ? atRiskSentence(t, risky) : facts.mode === 'hard' ? t('log.resetHardWarn') : '';
  return {
    // Literal keys per surface (not a computed `surface.resetTitle`) so the
    // check-i18n gate can see each key and its call site agree.
    title:
      facts.surface === 'log'
        ? t('log.resetTitle', { hash: facts.hash })
        : t('reflog.resetTitle', { hash: facts.hash }),
    content: `${t('log.resetBody', { mode: t(RESET_MODE_LABEL[facts.mode]) })}${
      notice ? ' ' + notice : ''
    }`,
    okText: t('log.resetConfirm'),
    cancelText: t('context.cancel'),
    okButtonProps: { danger: facts.mode === 'hard' },
  };
}
