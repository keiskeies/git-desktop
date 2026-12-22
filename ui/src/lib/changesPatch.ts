/**
 * Pure logic behind the commit panel's 「导出补丁」 entry (DESIGN.md 2.14.3
 * 创建「从提交/工作区变更生成 `.patch`」).
 *
 * The engine answers one scope per command — `stagedPatch` is HEAD → index,
 * `worktreePatch` is HEAD → worktree, and for both an empty `paths` list means
 * the whole scope (`core/src/app/session.rs:8210` for the worktree side,
 * `core/src/app/session.rs:8733` for the staged side) — so exporting the full
 * pending change set is two dispatches plus a join. This module owns the three
 * facts that can be checked without a shell: the payload shape, the join
 * semantics (including "nothing to export", which must never become a 0-byte
 * file), and the default file name. The panel keeps only the save ceremony
 * (dialog, write, toast) that is already its idiom.
 *
 * Known limitation of the two-command shape, deliberate and engine-bounded:
 * for a file with BOTH staged and worktree edits, the worktree half already
 * covers every changed path against HEAD (measured 2026-12-14,
 * .tmp/cpx-probe/logs/measure.log: applying the worktree half alone lands the
 * final content of the staged file too), so the combined document carries that
 * file twice — once HEAD → index, once HEAD → worktree. A plain `git apply` of
 * the document can then refuse the duplicated file (measured: exit 1, "patch
 * does not apply") while `git apply --3way` takes the same document cleanly
 * (measured: exit 0). Both halves are true patches of the scope each names;
 * only a naive "apply one after the other" reading double-counts. Fixing that
 * is engine work (one command answering the whole scope), not something the UI
 * can paper over without rewriting patch bodies.
 */
import type { RepoCommand, WhitespaceStrategy } from '../api/types';

/** Which halves the engine actually filled. 'empty' is a state, not an empty file. */
export type ChangesPatchCase = 'empty' | 'staged-only' | 'unstaged-only' | 'both';

export interface ChangesPatchDocument {
  case: ChangesPatchCase;
  /** Combined document; guaranteed non-blank whenever `case` is not 'empty'. */
  text: string;
}

/**
 * The join inserts one '\n' between the halves — each engine half already ends
 * with '\n' (measured 2026-12-14, .tmp/cpx-probe/logs/measure.log), so this is
 * exactly one blank line between the last hunk of the staged half and the first
 * `diff --git` of the worktree half. Basis, not decoration: `git apply --check`
 * accepts the document with zero, one or two blank lines between sections (the
 * blank line is inert to git — measured), and the engine's own multi-patch
 * joiner adds no separator between sections either (`core/src/domain/patch.rs:356`),
 * so nothing here invents a format; the blank line is free and keeps the two
 * halves visually separable for the human who opens the file. What was
 * deliberately NOT added: mbox `From `/`Subject ` headers — `git am` rejects
 * even a single clean engine half (measured: exit 128, "Patch format detection
 * failed."), so these documents are `git apply` material, and dressing them as
 * a mailbox would advertise a consumer they cannot serve.
 */
const JOIN = '\n';

/**
 * The two whole-scope dispatches, staged first: that is the order the panel's
 * own change tree reads (staged group above the worktree group) and it fixes
 * the half order of the joined document, because the panel joins in dispatch
 * order. `paths: []` is load-bearing — it is the engine's whole-scope answer,
 * the same empty-list contract the per-file exports rely on when they pass
 * exactly one path (`ui/src/components/diff/DiffArea.tsx:1146`).
 */
export function changesPatchCommands(
  repoId: string,
  strategy: WhitespaceStrategy,
): [Extract<RepoCommand, { type: 'stagedPatch' }>, Extract<RepoCommand, { type: 'worktreePatch' }>] {
  return [
    { type: 'stagedPatch', repoId, paths: [], strategy },
    { type: 'worktreePatch', repoId, paths: [], strategy },
  ];
}

/**
 * Combines the two engine answers. Emptiness is judged by `!text.trim()`, the
 * same test the existing exports use before they offer a file
 * (`ui/src/components/stash/StashPane.tsx:148`), so "nothing to export" is one
 * shared meaning everywhere; a whitespace-only half counts as empty and a
 * caller that writes text only on case !== 'empty' can never produce a 0-byte
 * patch.
 */
export function joinChangesPatch(stagedText: string, unstagedText: string): ChangesPatchDocument {
  const hasStaged = stagedText.trim() !== '';
  const hasUnstaged = unstagedText.trim() !== '';
  if (!hasStaged && !hasUnstaged) return { case: 'empty', text: '' };
  if (!hasUnstaged) return { case: 'staged-only', text: stagedText };
  if (!hasStaged) return { case: 'unstaged-only', text: unstagedText };
  return { case: 'both', text: stagedText + JOIN + unstagedText };
}

/** Characters Windows refuses inside a file name (its own naming rules). */
const WINDOWS_FORBIDDEN = /[<>:"/\\|?*\u0000-\u001f]/g;
/** Names Windows reserves wholesale, with or without an extension. */
const WINDOWS_RESERVED = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\..*)?$/i;

function usableBase(candidate: string): string | null {
  // The reserved check runs on the raw candidate: Windows refuses `con.txt` as
  // a whole name too, and stripping the extension here would let it back in.
  if (WINDOWS_RESERVED.test(candidate)) return null;
  // A trailing dot or space is not a refusal but a silent rewrite — Windows
  // stores `bad.` as `bad` — so the candidate is not the name the save dialog
  // would honor. Refuse it and let the fallback answer; sanitizing it to `bad`
  // would present a name the user never saw chosen.
  if (/[. ]$/.test(candidate)) return null;
  const cleaned = candidate.replace(WINDOWS_FORBIDDEN, '-');
  if (!cleaned || WINDOWS_RESERVED.test(cleaned)) return null;
  return cleaned;
}

/**
 * Default file name for the combined document: the repository's folder name —
 * data the app already has and the user already chose, the same derivation the
 * other exports use from their subject (`ui/src/components/stash/StashPane.tsx:25`
 * names after the stash entry, `ui/src/components/diff/DiffArea.tsx:1178` after
 * the file). The name only suggests; it must never block or lie, so an unusable
 * root falls back to the tab's display name and then to the literal 'changes'
 * the per-file export already uses as its own fallback.
 */
export function changesPatchFileName(repo: { name: string; root: string } | null): string {
  const segments = (repo?.root ?? '').split(/[\\/]+/);
  const base = usableBase(segments[segments.length - 1] ?? '') ?? usableBase(repo?.name ?? '') ?? 'changes';
  return `${base}.patch`;
}
