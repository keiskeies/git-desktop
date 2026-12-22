/**
 * The one place a close request is turned into a guarded decision (DESIGN.md 2.3
 * row ⑨, with `lib/editGuard`'s rule).
 *
 * `lib/editGuard` deliberately knows nothing about stores: it decides an answer from
 * the set it is handed, which is what lets it be unit-tested against the failures that
 * actually lose work. But the app has **eleven** close lanes (measured — see that
 * module's header), and the guard's answer is only as good as the set it is given. Two
 * hazards follow from resolving that set eleven times:
 *
 * 1. **The unmounted-panel bypass** (measured against the guard's own code). The guard
 *    intersects `targets.dirtyTabs` with `targets.ids`. A diff tab whose editor is open
 *    but not currently rendered — the user switched to another tab mid-edit, which is
 *    exactly when a 「Close Other Tabs」 happens — still holds unsaved text. A caller
 *    that resolves `ids` from its own widget state can hand over a set that omits it,
 *    and the guard then correctly finds nothing dirty and closes the tab. The fix
 *    cannot be "remember to include the editor tabs", written eleven times; it has to
 *    be structural, in the one function all lanes use.
 * 2. **Divergent scope.** The strip's 「Close Other Tabs」, the More menu's row and a
 *    palette command must resolve the same set. They do now, because the resolution
 *    lives here rather than beside each widget.
 *
 * So each lane passes its *intent* plus the ids it already knows, and this module adds
 * what a lane structurally cannot see. The guard stays pure, the two stores stay
 * unaware of each other, and each call site is one line.
 */
import { useDiffStore, type DiffTab } from '../store/diffStore';
import { dirtyTabs, openEditorTabIds } from '../store/editorStore';
import {
  guardClose,
  guardedReasonKey,
  isSingleTabClose,
  type CloseOutcome,
  type CloseRequest,
  type CloseTargetTab,
  type ConfirmHost,
  type Translate,
} from './editGuard';

/** The minimal toast shape {@link guardedClose} reports a refusal through. */
export interface NotifyHost {
  warning: (content: string) => unknown;
}

/** What a lane must hand over in addition to its intent. */
export interface GuardedCloseInput {
  request: CloseRequest;
  /**
   * The tabs this lane would close, as far as the lane itself knows. The resolver
   * widens this with the editor tabs it can see and this list cannot; it never narrows
   * it, so a lane that already resolves correctly keeps resolving correctly.
   */
  ids?: string[];
  /** The tab the request is about, when it is about one. */
  subjectId?: string | null;
  /** Repository whose session a repository-level request destroys, or whose tabs a bulk sweep covers. */
  scopeRepo?: string | null;
  /**
   * Every repository session a repository-level request destroys, for the strip lanes
   * that take down several at once (「Close Right」, 「Close Other Tabs」, 「Close
   * All」). With more than one entry the unsaved facts are read across repositories —
   * the refusal has to be true for the request as asked, and the bulk sentence must be
   * able to name a file in any of them.
   */
  scopeRepos?: readonly string[] | null;
  /** The nearest AntD modal host (`App.useApp().modal`). */
  modal: ConfirmHost;
  /**
   * Where to report a `guarded` refusal, supplied by every lane the user started with
   * a click or a key.
   *
   * A refusal changes nothing, so without a sentence on screen the control reads as
   * broken (DESIGN.md 4.10 honesty rules) — and a rule that eleven call sites each
   * phrase for themselves is a rule with eleven wordings. This module already owns
   * the answer, so it owns the sentence: `guardedReasonKey()` in, one toast out.
   * Omitted only by a caller that renders the reason itself (none today), which is
   * why it is optional rather than a second function.
   */
  notify?: NotifyHost | null;
  translate: Translate;
  /**
   * Runs with the final, widened id set once the answer is "close". Every caller must
   * do its follow-up bookkeeping here rather than after the return value, because a
   * prompted close answers synchronously with `cancelled` and acts later.
   */
  onConfirmed: (ids: string[]) => void;
}

/** Every diff tab of one repository, in strip order. */
function repoTabIds(repoId: string): string[] {
  return useDiffStore
    .getState()
    .tabs.filter((tab: DiffTab) => tab.repoId === repoId)
    .map((tab: DiffTab) => tab.id);
}

/**
 * Every diff tab of the subject's repository except the subject, in strip order.
 *
 * Deliberately repository-scoped rather than global, matching `diffStore.closeOthers`:
 * a global 「others」 would sweep repositories the user never asked about, and a
 * resolver wider or narrower than the store action it guards would prompt about the
 * wrong files — the prompt is the only place the user can see the scope, so the two
 * must agree.
 */
function otherTabIds(subjectId: string): string[] {
  const tabs = useDiffStore.getState().tabs;
  const subject = tabs.find((tab: DiffTab) => tab.id === subjectId);
  if (!subject) return [];
  return tabs
    .filter((tab: DiffTab) => tab.id !== subjectId && tab.repoId === subject.repoId)
    .map((tab: DiffTab) => tab.id);
}

/** The repository the set already belongs to, for a bulk lane with no stated scope. */
function repoOfIds(ids: readonly string[]): string | null {
  const tabs = useDiffStore.getState().tabs;
  for (const id of ids) {
    const tab = tabs.find((candidate: DiffTab) => candidate.id === id);
    if (tab) return tab.repoId;
  }
  return null;
}

/** The tab the single-file sentence should name, or null to let the guard pick. */
function subjectOf(subjectId: string | null | undefined): CloseTargetTab | null {
  if (!subjectId) return null;
  const tab = useDiffStore.getState().tabs.find((candidate: DiffTab) => candidate.id === subjectId);
  // `path` is on every variant of `DiffTab`, so no per-kind branch is needed; it is
  // the engine's canonical spelling, which is the name the discard sentence is about.
  return tab ? { id: tab.id, repoId: tab.repoId, path: tab.path } : null;
}

const REPO_LANES: readonly CloseRequest[] = ['repo-close', 'repo-others', 'repo-after', 'repo-all'];
const BULK_LANES: readonly CloseRequest[] = ['tab-others', 'tab-all'];

/**
 * Add every tab with an open editor that this request would also destroy.
 *
 * Only bulk lanes are widened. A single-tab lane must stay the command the user chose
 * — growing 「Close this tab」 into 「Close three tabs」 is a different action, and the
 * guard already prompts correctly when the dirty tab *is* in the set. A repository lane
 * is refused rather than prompted, so widening its set would imply the prompt names
 * files when the honest answer points at the per-tab decisions
 * (`inlineEdit.blockRepoDirty`).
 *
 * An editor tab joins only when it belongs to the repository the sweep covers, so the
 * widening cannot reach across repositories.
 *
 * And when that repository cannot be identified, nothing joins at all. The alternative
 * — treating an unknown scope as "no filter" — inverts the safety property this function
 * exists for: a bulk lane whose subject is already gone resolves to the empty set, and an
 * unfiltered widening would then *fill* that empty set with editors from every repository
 * the user never named, prompt about files `diffStore.closeOthers` would not even remove,
 * and on 「yes」 close them. An unresolvable scope is a no-op sweep, so the widening stays
 * a no-op too. The asymmetry is deliberate: missing an editor tab never destroys anything
 * (a tab outside `ids` is not closed), while adding the wrong one does.
 */
function widenWithEditors(ids: readonly string[], request: CloseRequest, scopeRepo?: string | null): string[] {
  if (!BULK_LANES.includes(request)) return [...ids];
  const editors = openEditorTabIds(null);
  if (editors.length === 0) return [...ids];
  const repo = scopeRepo ?? repoOfIds(ids);
  if (!repo) return [...ids];
  const known = new Set(ids);
  const out = [...ids];
  for (const tabId of editors) {
    if (known.has(tabId)) continue;
    const tab = useDiffStore.getState().tabs.find((candidate: DiffTab) => candidate.id === tabId);
    if (!tab) continue;
    if (tab.repoId !== repo) continue;
    out.push(tabId);
    known.add(tabId);
  }
  return out;
}

/**
 * Resolve the set a request would destroy, widened to include every open editor inside
 * it, then ask {@link guardClose}.
 *
 * The widening is this module's whole reason to exist. `openEditorTabIds` answers every
 * tab with an editor regardless of dirtiness, so the guard's own intersection still
 * decides which of them are worth a prompt — no dirtiness rule is duplicated here, and
 * a clean editor tab that happens to join the set costs nothing.
 *
 * `scopeRepo` is passed through untouched: for a repository-level request the guard
 * refuses on *any* unsaved tab in that repository, including one this resolver never
 * resolves into a set — which is the honest reading of "closing this repository
 * destroys that work".
 */
export function guardedClose(input: GuardedCloseInput): CloseOutcome {
  const { request, ids, subjectId, scopeRepo, scopeRepos, modal, notify, translate, onConfirmed } = input;

  const resolved =
    request === 'tab-others' && subjectId
      ? otherTabIds(subjectId)
      : request === 'tab-all' && scopeRepo
        ? repoTabIds(scopeRepo)
        : isSingleTabClose(request) && subjectId
          ? [subjectId]
          : (ids ?? []);
  // A bulk lane whose scope could not be resolved (`close-others` for a tab that is
  // already gone) resolves to the empty set, so the close is a clean no-op rather than
  // a sweep of repositories nobody named.
  //
  // A single-tab lane resolves to its subject, which is why that branch sits above the
  // caller's `ids`: eleven lanes stating `[subjectId]` each is eleven chances to forget
  // it, and forgetting it fails silently in the worst available way — an empty set, no
  // dirty tab found, and the tab closes. A caller that does pass `ids` still wins for
  // any lane where it means something else, because the branch only fires for the
  // requests whose set *is* the subject.

  const widened = widenWithEditors(resolved, request, scopeRepo);
  // One repository in scope narrows the facts to it, which is what keeps an unrelated
  // repository from holding a close hostage. Several sessions at once means the facts
  // must span them all, or the refusal the guard returns could not name the file that
  // caused it. A lane with both fields set on purpose (a bulk sweep inside one
  // repository that also happens to name that repository) stays narrowed.
  const spans = scopeRepos && scopeRepos.length > 1;
  const outcome = guardClose({
    request,
    targets: {
      ids: widened,
      // Strip order and repository-scoped, which is what the bulk sentence names.
      dirtyTabs: dirtyTabs(spans ? null : (scopeRepo ?? null)),
      scopeRepo,
      scopeRepos,
      subject: subjectOf(subjectId),
    },
    modal,
    translate,
    onConfirmed,
  });
  // A refusal is the one answer with no dialog of its own, so it needs a sentence from
  // somewhere. See {@link GuardedCloseInput.notify}.
  if (outcome === 'guarded') notify?.warning(translate(guardedReasonKey()));
  return outcome;
}

/**
 * Refuse a repository-tab close while any repository it destroys holds unsaved text.
 *
 * The repository lanes do not go through {@link guardedClose}'s set resolution,
 * because they are not a decision over tabs — they are a refusal over an engine
 * session (`REPOSITORY_REQUESTS` in `lib/editGuard`). That module's `'never'` answer
 * already encodes the rule; this is the same rule for the callers that sit where the
 * session actually dies (`appStore.closeTab`, which awaits `api.repoClose`) and have
 * no tab set to hand over: strip rows, middle-click, the `×`, the palette row, and the
 * shell chord when no diff tab is open. Without it, one `await` discards an open
 * editor — and a bulk row does it several times before the user sees anything.
 *
 * Returns whether the caller may proceed, rather than performing the close, because
 * every one of those callers has its own follow-up: an async action to `void`, a tab
 * to activate afterwards, or a loop already in flight. A caller that proceeds is a
 * caller the guard answered "nothing is at stake".
 *
 * `scopeRepos` is the plural of `scopeRepo` for the strip's bulk rows (「Close Right」,
 * 「Close Other Tabs」, 「Close All」): each destroys several sessions, so the refusal
 * has to be true for the request as asked. The sweep stays **all-or-nothing** on
 * purpose — a partial close would be its own lie, four tabs asked and two closed, with
 * a toast naming a file in one of the ones that stayed. Turning it into per-tab
 * prompts is what the tab strip's own close lanes are for.
 *
 * The refusal toasts itself, for the same reason {@link GuardedCloseInput.notify}
 * exists: a refusal changes nothing, so an unexplained no-op reads as a broken control
 * (DESIGN.md 4.10 honesty rules), and eleven call sites would phrase it eleven ways.
 */
export function guardedRepoClose(input: {
  request: CloseRequest;
  scopeRepo?: string | null;
  scopeRepos?: readonly string[] | null;
  notify?: NotifyHost | null;
  translate: Translate;
}): boolean {
  const destroyed = new Set<string>();
  if (input.scopeRepo) destroyed.add(input.scopeRepo);
  for (const repoId of input.scopeRepos ?? []) destroyed.add(repoId);
  const blocked = [...destroyed].some((repoId) => dirtyTabs(repoId).length > 0);
  if (blocked) input.notify?.warning(input.translate(guardedReasonKey()));
  return !blocked;
}

/** Whether a request destroys an engine session rather than a reading — the shell's pre-check. */
export function isRepositoryCloseRequest(request: CloseRequest): boolean {
  return REPO_LANES.includes(request);
}
