import type { WorktreeAddTarget, WorktreeDto } from '../api/types';

/**
 * What the Add Worktree dialog can offer when git refuses a submission with
 * "that branch is already checked out in another worktree" (DESIGN.md 2.11.3
 * 「Open Worktree」).
 *
 * The engine's own sentence is true and useless: it does not say *where* the branch is,
 * and it leaves the user holding the same form. Everything needed to do better is already
 * in memory — the pane's worktree list and what the dialog just submitted — and the
 * engine deliberately does not hand the answer over: the error's `context` is the
 * scrubbed command and the scrubbed stderr glued into one string
 * (`GitOutput::context` in `core/src/adapters/cli.rs`, carried by `worktree_failure` in
 * the same file), so it proves only that *some* path appears in some text. Displaying
 * that through `messageDetailOf` is fine; parsing a location out of stderr would bind the
 * UI to a sentence git is free to reword. Hence: resolve the holder from the list, never
 * from the error text.
 *
 * Everything above `registerWorktreeRowOpener` is pure. The relay at the bottom of this
 * module is not a decision and is kept here rather than in a prop because the dialog is
 * mounted once in DialogHost and can be opened by the command palette while the pane is
 * unmounted — no prop could reach a handler that does not exist right now.
 */

/**
 * Wire code for git's refusal. Source: `ports::E_WORKTREE_BRANCH_IN_USE`
 * (`core/src/ports/mod.rs`), which `classify_worktree_error`
 * (`core/src/domain/worktree.rs`) mints from the stderr line
 * "is already used by worktree at …". Spelled as a constant and cited for the same
 * reason `WorktreePane.tsx` pins `DIRTY_CODE`: it is a wire value, not a number, and the
 * place that defines it must be findable from the place that consumes it.
 */
const BRANCH_IN_USE_CODE = 'E_WORKTREE_BRANCH_IN_USE';

/**
 * What the dialog may offer, as copy keys — the component translates, same split as
 * `worktreeDirty.ts`: the decision is testable and both locales are provable
 * (`scripts/check-i18n.mjs`) only while the strings stay in the catalogue.
 */
export type BranchInUseDecision =
  /**
   * Not this refusal, or this submission named no branch: the engine's sentence stands
   * alone, exactly as before this module existed.
   */
  | { kind: 'not-applicable' }
  | {
      kind: 'linked-holder' | 'main-holder' | 'no-holder';
      /** The working copy holding the branch, or `null` when no listed row does. */
      row: WorktreeDto | null;
      /**
       * The submitted revision the refusal is about — a detached retry detaches at
       * exactly this string, not at anything re-read from the fields afterwards.
       */
      candidate: string;
      /** Sentence leading the action row: which folder holds it, or why the list cannot answer. */
      noteKey: string;
      /**
       * Opens the holder. `null` when there is nothing to open: no listed row holds it,
       * or the holder is the folder already on screen — a button that activates the tab
       * the user is looking at does nothing, and dead controls are forbidden.
       */
      openKey: string | null;
      /**
       * Re-submits as a detached checkout at the candidate. Offered only where the list
       * proved the candidate exists as a checked-out branch; in the stale case its fate
       * would rest on data we could not read.
       */
      detachKey: string | null;
      /**
       * Re-reads the list — the pane's own refresh label, because it triggers the pane's
       * own call. Only the stale case gets it, and it is the only button that case has.
       */
      refreshKey: string | null;
    };

/**
 * Classify one failed submission.
 *
 * `rows` must be the list the user was looking at when they submitted (the dialog reads
 * it the same way its branch-name suggestion does), so the decision and the screen can
 * never disagree mid-request.
 */
export function worktreeBranchInUse(
  code: string,
  target: WorktreeAddTarget,
  rows: readonly WorktreeDto[],
): BranchInUseDecision {
  if (code !== BRANCH_IN_USE_CODE) return { kind: 'not-applicable' };

  // Which submission this refusal can possibly be about. Exhaustive with no `default`,
  // the rule `worktreeDirty.ts` states for shape-dependent code: a fourth submission
  // shape must be a compile error here, not a silent "nothing was submitted".
  let candidate: string | null;
  switch (target.type) {
    case 'new_branch':
      // In practice `add -b` on an existing name refuses as `E_WORKTREE_BRANCH_EXISTS`
      // ("a branch named '…' already exists") before the registration is consulted —
      // but the name is the only branch this submission could have collided with, so a
      // reworded git still gets the right lookup.
      candidate = target.name;
      break;
    case 'checkout':
      candidate = target.revision;
      break;
    case 'detached':
      // Detaching checks no branch out, so there is nothing a registration can collide
      // with. If the code ever arrives with this shape there is no submitted branch to
      // look up, and guessing one from the revision would read `HEAD~2` as a branch name.
      candidate = null;
      break;
  }
  if (candidate === null) return { kind: 'not-applicable' };

  // Exact equality against `row.branch`, nothing looser. The DTO documents that the
  // field carries the branch *without* `refs/heads/`, so a shorthand or full-ref spelling
  // can fail this match — and the `no-holder` arm below is built to fail safe. Rows that
  // are not on a branch carry no branch at all (detached, bare, mid-operation), so they
  // can never hold one. `find` is first-match, not best-match: git guarantees at most one
  // holder, so the only lists where two rows could match are corrupt ones, and a
  // deterministic answer beats a clever one.
  const holder = rows.find((row) => row.branch === candidate);
  if (!holder) {
    return {
      kind: 'no-holder',
      row: null,
      candidate,
      noteKey: 'worktree.inUseStale',
      openKey: null,
      // The one arm where writing must not be offered: the candidate is unproven, so the
      // honest exit is to re-read the list, not to gamble on a button.
      detachKey: null,
      refreshKey: 'worktree.refresh',
    };
  }
  // The three-way note, in the order the facts bite: if the holder is the row the
  // current tab is showing, the sentence is the whole answer — activating the tab the
  // user is already looking at is a dead control, so no button repeats it. Otherwise the
  // note names which folder holds the branch, and the button says what kind of folder it
  // opens: 「打开该工作区」 has to be about something when the list holds several rows.
  // `row.main` — not a path or name comparison — is what the DTO documents as the main
  // working copy.
  const sentence = holder.current ? 'worktree.inUseHere' : holder.main ? 'worktree.inUseMain' : 'worktree.inUseLinked';
  const opener = holder.current ? null : holder.main ? 'worktree.inUseOpenMain' : 'worktree.inUseOpen';
  return {
    kind: holder.main ? 'main-holder' : 'linked-holder',
    row: holder,
    candidate,
    noteKey: sentence,
    openKey: opener,
    detachKey: 'worktree.inUseDetach',
    refreshKey: null,
  };
}

/**
 * The pane's row-opener, in a module slot instead of a prop — see the header note for why
 * no prop could work. While the pane is mounted it publishes its own `open`; while it is
 * not, `requestWorktreeRowOpen` answers `false` and the dialog runs the same primitive
 * (`openRepository` + `worktree.openFailed`) itself.
 *
 * Last registrant owns the slot: the app mounts one worktree pane at a time, and the
 * identity guard in the cleanup means the StrictMode dev remount (mount, cleanup, mount)
 * cannot unregister the live handler on the way out.
 */
type WorktreeRowOpener = (row: WorktreeDto) => void | Promise<void>;

let rowOpener: WorktreeRowOpener | null = null;

/** Publishes `opener` as the pane's row-opener; returns the cleanup the effect must run. */
export function registerWorktreeRowOpener(opener: WorktreeRowOpener): () => void {
  rowOpener = opener;
  return () => {
    if (rowOpener === opener) rowOpener = null;
  };
}

/**
 * Asks the pane to open `row`. `false` means no pane was listening (a palette-opened
 * dialog), and the caller must fall back.
 */
export function requestWorktreeRowOpen(row: WorktreeDto): boolean {
  if (!rowOpener) return false;
  void rowOpener(row);
  return true;
}
