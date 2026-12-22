/**
 * The close guard for tabs that can hold unsaved text (DESIGN.md 2.3 row ⑨).
 *
 * Row ⑨ turns a diff tab into something that can carry work the disk does not
 * have. Before it, every close path in the app could discard a tab silently and
 * that was fine — a diff view holds nothing but a reading. Now an unconfirmed
 * close is a data-loss path, and this app has **eleven** of them (measured):
 * the tab strip's ✕ and its middle-click, the tab's own context menu, the
 * More-menu close / close-others / close-all, the shell's `close-innermost`
 * chord (`App.tsx`), the command palette's close rows, and three repository
 * closes (`RepoTabStrip` / `appStore.closeTab`). A rule that lives in the panel
 * covers one of those. So the rule is data here, and every surface calls
 * {@link guardClose}.
 *
 * Why a pure module rather than a hook: the decision needs to be unit-tested
 * against the failures that actually lose work — a bulk close that asks about one
 * file and closes several, a cancelled prompt that closes anyway, a repository
 * close that quietly destroys a session. Those are answers, not DOM. The modal and
 * the close function are injected for the same reason {@link lib/recoveryOps}
 * takes its translate function: the logic is testable with a two-field fake.
 *
 * What is deliberately *not* here: a `beforeunload` / window-close hook. There is
 * no `on_window_event` handler anywhere in this shell (measured), so every way to
 * lose a tab is in-app and can be guarded in-app. A native "app is quitting" prompt
 * would be a second, worse prompt: a commercial desktop app must not turn every
 * Alt-F4 into a modal. If window-level quit guarding is added later, it calls this
 * same function with a `repo`-shaped target set — the rule has one home either way.
 */
import { UPDATE_REPORT_MAX_ROWS } from './updateReport';

/**
 * Which close was asked for. Grouped by *what else the close destroys*, because
 * that is what decides the answer — not by which widget the user clicked.
 *
 * Kept as a string union rather than a couple of booleans because the
 * shell-facing lanes (`close-innermost`, the palette, the repository strip) have to
 * name themselves honestly: a future reader must be able to see that the chord and
 * the ✕ were considered separately, since they are separate call sites and one of
 * them was silent until this file existed.
 */
export type CloseRequest =
  /** The ✕ on a diff tab. */
  | 'tab-close-button'
  /** Middle-click on a diff tab. */
  | 'tab-middle'
  /** A tab's context-menu 「Close」. */
  | 'tab-menu'
  /** Esc, the ✕ on the inline panel itself, or a backdrop click. */
  | 'tab-self'
  /** 「Close Other Tabs」. */
  | 'tab-others'
  /** 「Close All Tabs」 in this repository. */
  | 'tab-all'
  /** The shell chord aimed at the innermost surface (`App.tsx`). */
  | 'innermost'
  /** The command palette's close-tab row. */
  | 'palette-close-tab'
  /** Close one repository tab. */
  | 'repo-close'
  /** Close the other repository tabs. */
  | 'repo-others'
  /** Close the repository a diff was opened from, after its last diff closed. */
  | 'repo-after'
  /** Close every repository tab. */
  | 'repo-all';

/** How this request may touch unsaved work. */
type GuardKind = 'none' | 'one' | 'many' | 'never';

/**
 * The requests that destroy something besides a reading — the engine session and
 * every diff tab inside it.
 *
 * These get a refusal rather than a discard prompt, and the reasoning is not
 * caution about clicks, it is that the prompt would be a lie. One
 * 「Discard 4 unsaved files?」 over a repository close asks the user to approve, in
 * one yes, the loss of several files whose text is on screens they cannot see from
 * here — and then destroys the session that would make a later reload possible.
 * The honest answer is the one that points at the per-tab decisions, where each
 * file can be seen and answered on its own (`inlineEdit.blockRepoDirty`).
 *
 * This makes repository close *stricter* than the tabs inside it, which is the
 * right direction for an irreversible action: 4.10's honesty rules let a control
 * be refused with a reason, and a reason that names the next step
 * ({@link guardedReasonKey}) is a usable answer.
 */
const REPOSITORY_REQUESTS: readonly CloseRequest[] = [
  'repo-close',
  'repo-others',
  'repo-after',
  'repo-all',
];

/** The requests that target one named tab, whatever widget they came from. */
const SINGLE_REQUESTS: readonly CloseRequest[] = [
  'tab-close-button',
  'tab-middle',
  'tab-menu',
  'tab-self',
  'innermost',
  'palette-close-tab',
];

/**
 * How a request is allowed to treat unsaved work.
 *
 * A table rather than an `if` chain in the guard so the shape of the policy stays
 * reviewable in one place: adding a close lane means adding one row here, and the
 * exhaustive type-check on {@link CloseRequest} is what forces that decision
 * instead of a default branch quietly deciding it (the same argument
 * `lib/stageScope.ts` makes for its scope table).
 */
function guardKindOf(request: CloseRequest): GuardKind {
  if (REPOSITORY_REQUESTS.includes(request)) return 'never';
  if (SINGLE_REQUESTS.includes(request)) return 'one';
  return 'many';
}

/** Whether this close can be aimed at a tab at all — the guard's own pre-check. */
export function isRepositoryClose(request: CloseRequest): boolean {
  return REPOSITORY_REQUESTS.includes(request);
}

/**
 * Whether this close is aimed at exactly one named tab.
 *
 * The resolver needs this because the answer decides how it computes the set: a
 * single-tab request *is* its subject, so a caller that states a `subjectId` and leaves
 * `ids` out still means that one tab. Without the rule the empty set would be handed
 * down, the guard would correctly find nothing dirty in it, and a dirty tab would close
 * with no prompt — the one failure this module exists to prevent, reproduced by the
 * resolver instead of by a caller. Deriving it from {@link SINGLE_REQUESTS} rather than
 * restating the list keeps the two halves reading one table.
 */
export function isSingleTabClose(request: CloseRequest): boolean {
  return SINGLE_REQUESTS.includes(request);
}

/** A tab the guard may be asked about, reduced to what the decision reads. */
export interface CloseTargetTab {
  id: string;
  repoId: string;
  path: string;
}

/** The dirty facts the guard needs, as data the caller already has. */
export interface CloseDirtyFacts {
  /** Unsaved tabs, in strip order — the order the names are listed in. */
  dirtyTabs: CloseTargetTab[];
}

/**
 * The set a request would actually close, resolved by the caller.
 *
 * Resolution stays outside because only the caller knows its own topology:
 * `tab-others` needs the strip's tab list minus one, `repo-after` needs the diffs
 * belonging to a repository, `innermost` needs the shell's "what is on top"
 * answer. The guard's job starts at "here is the set" and is only about whether
 * that set may be closed — which is exactly why the same guard serves eleven
 * call sites without learning about any of them.
 *
 * `ids` are the tabs to close. `scopeRepo` is the repository the request belongs
 * to when it is a repository-level one, so {@link guardKindOf} `never` can refuse
 * even when the caller computed an empty tab set: what the request destroys is the
 * session, not the tabs it happens to have resolved.
 *
 * `scopeRepos` is the plural of the same question, for the lanes that destroy more
 * than one session at once — 「Close Right」, 「Close Other Tabs」 and 「Close All」
 * over the repository strip each close several engine sessions. A refusal aimed at
 * one repository would be the wrong answer for those: the user would be told to go
 * close the tabs of the repository they did *not* put at risk. Passing every
 * destroyed repository makes the refusal true for the request as asked. Callers
 * with one repository in scope pass `scopeRepo` alone; the guard reads the union of
 * both, so an existing single-repo caller keeps answering exactly as before.
 *
 * Note what is *absent*: no dirty flag per id. Dirtiness is read out of
 * {@link CloseDirtyFacts} intersected with `ids`, because a caller that passes a
 * dirty tab in one field and claims it clean in another would be a bug the guard
 * could not see — and the answer it produces is a destroyed file. One source, so the
 * two cannot disagree.
 */
export interface CloseTargets extends CloseDirtyFacts {
  /** Tabs this request would close, in strip order. */
  ids: string[];
  /** Repository whose session the request destroys, for the repository lanes. */
  scopeRepo?: string | null;
  /**
   * Every repository session the request destroys, for the lanes that destroy more
   * than one. Read as the union with {@link CloseTargets.scopeRepo}; see the header
   * of this interface for why one repository is not always the honest scope.
   */
  scopeRepos?: readonly string[] | null;
  /**
   * The tab the request is about, when it is about one. Only used to choose which
   * dirty tab a single-tab sentence names; a subject outside `ids` is ignored.
   */
  subject?: CloseTargetTab | null;
}

/** The outcome, so each caller can do its own follow-up bookkeeping. */
export type CloseOutcome =
  /** Closed (or there was nothing dirty to protect and it closed directly). */
  | 'closed'
  /** The user declined the prompt; nothing changed. */
  | 'cancelled'
  /**
   * Refused without a prompt: a repository-level close while unsaved text exists.
   * The caller must not close and should surface {@link guardedReasonKey}.
   */
  | 'guarded';

/** Why a `guarded` answer happened, as a message key for the caller to show. */
export function guardedReasonKey(): string {
  return 'inlineEdit.blockRepoDirty';
}

/**
 * The options object handed to the confirm dialog.
 *
 * A structural type rather than AntD's `ModalFuncProps` because the guard must be
 * testable without a React tree — the same reason {@link lib/recoveryOps} never
 * imports a component. AntD's `modal.confirm` accepts this shape: every field is
 * optional there, and these types are narrower, not wider.
 */
export interface ConfirmOptions {
  title: string;
  content: string;
  okText: string;
  /** Always the app's one word for the safe answer (`context.cancel`). */
  cancelText: string;
  /** The loss is real and unrecoverable, so the affirmative action is styled dangerous. */
  okButtonProps: { danger: true };
  onOk: () => void;
  onCancel: () => void;
}

/** The minimal dialog shape {@link guardClose} drives. */
export interface ConfirmHost {
  confirm: (options: ConfirmOptions) => unknown;
}

/** Translate, injected the way every other pure module in `lib/` takes it. */
export type Translate = (key: string, options?: Record<string, unknown>) => string;

/**
 * The tab paths a discard prompt names before it says 「and N more」.
 *
 * Five, the app's established row window for a named path list:
 * `UPDATE_REPORT_MAX_ROWS` (`lib/updateReport.tsx`) documents that number and its
 * source (`.ag-checkout-blocked-list` in `styles/app.css`, capped at five
 * `--ag-change-row-h` rows for exactly this "name the rows, then admit there are
 * others" shape). One difference matters here and is the reason for re-exporting
 * the constant instead of re-deriving it: that panel *scrolls*, a confirm dialog
 * does not, so past the fifth name the count is the only honest signal left — which
 * is the same argument that constant already makes for itself.
 */
export const DISCARD_PATHS_NAMED = UPDATE_REPORT_MAX_ROWS;

/**
 * Join path names for a sentence, in the reader's own locale.
 *
 * `Intl.ListFormat` rather than `', '`: the list is read aloud inside a question,
 * and the conjunction a locale uses there is not a comma plus 「and」
 * (zh-CN has no separator at all: 「a、b 和 c」). The locale comes from the
 * translate function's own `language` field when one is present — every call site
 * passes `useTranslation`'s `t`, which carries it — so the sentence and its list
 * cannot disagree about language.
 *
 * The fallback join exists because `Intl` is a platform surface, not a guarantee
 * inside this codebase's own boundaries: an older WebView2 runtime without the
 * list-format data would otherwise throw inside a dialog that is trying to
 * *prevent* data loss. A bare comma join is less elegant and strictly better than
 * a crash at the moment the user needs an answer.
 */
export function joinPaths(paths: readonly string[], locale?: string): string {
  const list = paths.filter((path) => path.length > 0);
  if (list.length === 0) return '';
  try {
    const formatter = new Intl.ListFormat(locale || undefined, {
      style: 'long',
      type: 'conjunction',
    });
    return formatter.format(list);
  } catch {
    return list.join(', ');
  }
}

/**
 * The body sentence for a multi-tab discard, naming what is at stake.
 *
 * Split out because it is the part with a boundary condition: the named set is cut
 * to {@link DISCARD_PATHS_NAMED}, the remainder is counted rather than dropped, and
 * a body that names nothing while claiming 「these tabs」 would leave the user
 * agreeing to something they cannot check. Plural handling lives in the copy
 * (`_one` / `_other`), which is why `count` is passed to `translate` as a number.
 */
export function discardBodyMany(
  dirty: readonly CloseTargetTab[],
  translate: Translate,
  locale?: string
): string {
  const named = dirty.slice(0, DISCARD_PATHS_NAMED).map((tab) => tab.path);
  const rest = dirty.length - named.length;
  const listed =
    rest > 0
      ? joinPaths(named, locale) + ' ' + translate('inlineEdit.discardMore', { count: rest })
      : joinPaths(named, locale);
  return translate('inlineEdit.discardManyBody', { count: dirty.length, paths: listed });
}

/**
 * The locale a `t` function reports, when it reports one.
 *
 * Exported because every caller of {@link joinPaths} needs it: the list and the
 * sentence around it must not disagree about language, and the only evidence of
 * the language available at a call site is the translate function itself.
 */
export function localeOf(translate: Translate): string | undefined {
  const language = (translate as { language?: unknown }).language;
  return typeof language === 'string' ? language : undefined;
}

/**
 * Decide one close request against the unsaved work it would discard.
 *
 * The three answers, and why they are the only three:
 *
 * - **nothing dirty → close.** No prompt, because a prompt where nothing is at
 *   stake trains the user to answer dialogs without reading them — which is what
 *   makes the prompt that *does* matter fail.
 * - **one tab dirty → name it.** 「Discard changes in src/app.ts?」 The panel itself
 *   already shows the path, but a tab strip and a keyboard chord do not, and the
 *   one case where the user cannot see which file is meant is the case where a
 *   wrong yes costs the most.
 * - **several → count them and name what fits.** A per-file prompt per close would
 *   be four dialogs in a row for one intent, and the honest alternative to that is
 *   not "guess one file" — it is the count plus the names that fit
 *   ({@link discardBodyMany}).
 * - **repository-level → refuse.** See {@link REPOSITORY_REQUESTS}.
 *
 * The prompt is answered through `onOk` / `onCancel`, so the returned outcome for
 * the prompted cases is `'cancelled'`: the synchronous answer to "did this close
 * happen?" is no. Callers that need the confirmed moment do their follow-up
 * bookkeeping inside `onConfirmed`, which is the shape the bulk lanes already need
 * (a close-all must not select a new active tab before the answer exists).
 */
export function guardClose(input: {
  request: CloseRequest;
  targets: CloseTargets;
  modal: ConfirmHost;
  translate: Translate;
  /** Runs after the user agreed — or immediately, when nothing was dirty. */
  onConfirmed: (ids: string[]) => void;
}): CloseOutcome {
  const { request, targets, modal, translate, onConfirmed } = input;
  const kind = guardKindOf(request);
  const dirty = targets.dirtyTabs.filter((tab) => targets.ids.includes(tab.id));

  if (kind === 'never') {
    // The session is what is at risk, so a request that destroys one is refused on
    // any unsaved tab in that repository — including one the caller never resolved
    // into `ids`, which is the whole reason `scopeRepo` exists as an input. A lane
    // that destroys several sessions reads the plural field too, so the refusal
    // covers every repository the request would actually take down.
    const destroyed = new Set<string | null>(targets.scopeRepos ?? []);
    if (targets.scopeRepo) destroyed.add(targets.scopeRepo);
    const repoDirty = targets.dirtyTabs.some((tab) => destroyed.has(tab.repoId));
    if (repoDirty) return 'guarded';
    onConfirmed(targets.ids);
    return 'closed';
  }

  if (kind === 'one') {
    if (dirty.length === 0) {
      onConfirmed(targets.ids);
      return 'closed';
    }
    // The named file is the one that is dirty, not whatever the caller pointed at:
    // a caller that resolves the tab wrong must not be able to close an unsaved tab
    // by naming a clean one, and a chord that passes no subject still gets the
    // honest sentence, because the dirty tab is in the set it handed over.
    const named = targets.subject
      ? dirty.find((tab) => tab.id === targets.subject?.id)
      : undefined;
    const subject = named ?? dirty[0];
    modal.confirm({
      title: translate('inlineEdit.discardOneTitle', { path: subject.path }),
      content: translate('inlineEdit.discardOneBody'),
      okText: translate('inlineEdit.discardOk'),
      cancelText: translate('context.cancel'),
      okButtonProps: { danger: true },
      onOk: () => onConfirmed(targets.ids),
      onCancel: () => undefined,
    });
    return 'cancelled';
  }

  if (dirty.length === 0) {
    onConfirmed(targets.ids);
    return 'closed';
  }
  if (dirty.length === 1) {
    // One file is at stake even though the request was bulk (「Close Other Tabs」
    // over a strip with one dirty tab). The single-file sentence is the one that can
    // name it, and naming it is the whole point of asking.
    modal.confirm({
      title: translate('inlineEdit.discardOneTitle', { path: dirty[0].path }),
      content: translate('inlineEdit.discardOneBody'),
      okText: translate('inlineEdit.discardOk'),
      cancelText: translate('context.cancel'),
      okButtonProps: { danger: true },
      onOk: () => onConfirmed(targets.ids),
      onCancel: () => undefined,
    });
    return 'cancelled';
  }
  modal.confirm({
    title: translate('inlineEdit.discardManyTitle', { count: dirty.length }),
    content: discardBodyMany(dirty, translate, localeOf(translate)),
    okText: translate('inlineEdit.discardOk'),
    cancelText: translate('context.cancel'),
    okButtonProps: { danger: true },
    onOk: () => onConfirmed(targets.ids),
    onCancel: () => undefined,
  });
  return 'cancelled';
}
