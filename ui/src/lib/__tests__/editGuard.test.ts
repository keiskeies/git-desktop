/**
 * Unit tests for the close guard (DESIGN.md 2.3 row ⑨ — inline editing turns
 * every close path into a potential data-loss path).
 *
 * `lib/editGuard.ts` is pure on purpose: the answers it owes are not DOM facts,
 * and each of these tests exists to catch a class of failure that silently
 * destroys user work. What each group falsifies:
 * - the no-prompt and cancel tests fail if a close ever happens without an
 *   answer (a cancelled prompt that closes anyway) or if the app learns to
 *   raise dialogs where nothing is at stake — prompt fatigue is what makes the
 *   prompt that matters fail;
 * - the single-tab tests fail if the prompt does not name the dirty file, is
 *   not styled as the loss it is, or closes before the answer exists;
 * - the bulk tests fail if one intent produces one dialog per file, if the
 *   count lies, or if names past the cap are dropped instead of counted — a
 *   body that says "these tabs" without naming what "these" covers is an
 *   uncheckable yes;
 * - the intersection tests fail if dirtiness is read from anywhere but
 *   `dirtyTabs ∩ ids`: a clean close that prompts, or a dirty tab outside the
 *   closed set leaking into the body it must not name;
 * - the repository tests fail if a session-destroying close is ever allowed
 *   past an unsaved tab in its repo — including a tab the caller never
 *   resolved into `ids`, which is the whole reason `scopeRepo` exists;
 * - the `scopeRepos` tests fail if the lanes that destroy several sessions at
 *   once read their unsaved facts from only one of them, if the two scope
 *   fields are consulted in preference of each other rather than as a union,
 *   if an empty list is read as "every repository", or if the plural field
 *   leaks into a tab-level close and makes a prompt name files it is not
 *   closing;
 * - the table over `EXPECTED_POLICY` fails the day a new `CloseRequest` lane
 *   joins the union without its guard kind being decided here (the
 *   `Record<CloseRequest, …>` makes omission a type error and the loop makes a
 *   wrong row a test failure);
 * - the join tests fail if a missing `Intl.ListFormat` crashes the very dialog
 *   that is trying to prevent the loss, or if the sentence and its path list
 *   disagree about locale.
 *
 * Copy is asserted as KEYS plus interpolation arguments — the fake translate
 * records `{ key, options }` and renders them into the returned string, so a
 * renamed leaf or a wrong `{{count}}` fails here, and no test depends on an
 * English sentence. The measured `en-US` `Intl.ListFormat` strings pinned in
 * the join tests are what this Node produces (Oxford comma included); they are
 * the one place a real rendered string is asserted, per the fallback's own
 * contract.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  DISCARD_PATHS_NAMED,
  guardClose,
  guardedReasonKey,
  isRepositoryClose,
  joinPaths,
} from '../editGuard';
import type {
  CloseRequest,
  CloseTargetTab,
  CloseTargets,
  ConfirmHost,
  ConfirmOptions,
  Translate,
} from '../editGuard';
import { UPDATE_REPORT_MAX_ROWS } from '../updateReport';

/** Translation stub recording every `{ key, options }`; renders them back out. */
function makeT(language: string | undefined): { t: Translate; calls: { key: string; options?: Record<string, unknown> }[] } {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = ((key: string, options?: Record<string, unknown>) => {
    calls.push({ key, options });
    return options ? `${key}:${JSON.stringify(options)}` : key;
  }) as Translate & { language?: string };
  if (language !== undefined) t.language = language;
  return { t, calls };
}

/** Dialog stub: records each `ConfirmOptions` so the test can answer it. */
function makeModal(): { modal: ConfirmHost; prompts: ConfirmOptions[] } {
  const prompts: ConfirmOptions[] = [];
  return {
    prompts,
    modal: {
      confirm: (options) => {
        prompts.push(options);
        return null;
      },
    },
  };
}

/** One dirty tab, repo `r1`, path derived from its id. */
function tab(id: string, repoId = 'r1'): CloseTargetTab {
  return { id, repoId, path: `src/${id}.ts` };
}

/**
 * One guard decision end to end. The fake `t` reports `language: 'en-US'` by
 * default so `joinPaths` is deterministic; tests that care about the fallback
 * or about an absent locale say so explicitly.
 */
function run(
  request: CloseRequest,
  targets: CloseTargets,
  language = 'en-US'
): {
  outcome: ReturnType<typeof guardClose>;
  calls: { key: string; options?: Record<string, unknown> }[];
  prompts: ConfirmOptions[];
  confirmed: string[][];
} {
  const { t, calls } = makeT(language);
  const { modal, prompts } = makeModal();
  const confirmed: string[][] = [];
  const outcome = guardClose({
    request,
    targets,
    modal,
    translate: t,
    onConfirmed: (ids) => confirmed.push([...ids]),
  });
  return { outcome, calls, prompts, confirmed };
}

/** The interpolation arguments the first `key` translate call received. */
function argsOf(
  calls: { key: string; options?: Record<string, unknown> }[],
  key: string
): Record<string, unknown> | undefined {
  return calls.find((call) => call.key === key)?.options;
}

/* ---------------------------------------------------------------------------
 * The three synchronous answers: closed, cancelled, guarded.
 * ------------------------------------------------------------------------- */

test('a close with nothing dirty closes directly — a free dialog trains users to click through the real one', () => {
  const r = run('tab-close-button', { ids: ['t3', 't1', 't2'], dirtyTabs: [] });
  assert.equal(r.outcome, 'closed');
  assert.equal(r.prompts.length, 0, 'nothing was at stake, so nothing may be asked');
  // "Exactly the ids passed in, in order" — the caller's follow-up bookkeeping
  // (active-tab selection) depends on the set being what it handed over.
  assert.deepEqual(r.confirmed, [['t3', 't1', 't2']]);
});

test('one dirty tab raises exactly one dangerous prompt naming the file — and closes nothing before the answer', () => {
  const r = run('tab-close-button', { ids: ['t1'], dirtyTabs: [tab('t1')] });
  assert.equal(r.outcome, 'cancelled', 'the synchronous answer to "did it close?" is no');
  assert.equal(r.prompts.length, 1);
  assert.equal(r.confirmed.length, 0, 'a prompt on screen is not a close');
  const prompt = r.prompts[0];
  // The tab strip does not show the path; a yes that cannot say which file is
  // meant is the expensive kind of yes.
  assert.equal(prompt.title, 'inlineEdit.discardOneTitle:{"path":"src/t1.ts"}');
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardOneTitle'), { path: 'src/t1.ts' });
  assert.equal(prompt.content, 'inlineEdit.discardOneBody');
  assert.equal(prompt.okText, 'inlineEdit.discardOk');
  assert.equal(prompt.cancelText, 'context.cancel', 'the safe answer is spelled the same way app-wide');
  assert.deepEqual(prompt.okButtonProps, { danger: true }, 'the loss is unrecoverable, so the yes is styled like it');
});

test('answering the single prompt yes closes exactly the ids the prompt was raised over', () => {
  const r = run('tab-menu', { ids: ['t7'], dirtyTabs: [tab('t7')] });
  assert.equal(r.confirmed.length, 0);
  r.prompts[0].onOk();
  assert.deepEqual(r.confirmed, [['t7']]);
});

test('answering the single prompt no never closes anything — not now, not by a late callback', () => {
  const r = run('tab-middle', { ids: ['t1'], dirtyTabs: [tab('t1')] });
  assert.equal(r.outcome, 'cancelled');
  r.prompts[0].onCancel();
  assert.equal(r.confirmed.length, 0, 'a declined discard must be a no-op with no delayed close');
});

test('a subject naming a clean tab cannot hide the dirty tab it wraps', () => {
  const clean = tab('clean');
  const dirty = tab('dirty');
  // A chord that reports the wrong tab on top must still get the honest
  // sentence: the named file is the one that is dirty, not the one pointed at.
  const a = run('innermost', { ids: [clean.id, dirty.id], subject: clean, dirtyTabs: [dirty] });
  assert.deepEqual(argsOf(a.calls, 'inlineEdit.discardOneTitle'), { path: 'src/dirty.ts' });
  // A subject outside `ids` is ignored the same way.
  const b = run('innermost', { ids: [dirty.id], subject: tab('elsewhere'), dirtyTabs: [dirty] });
  assert.deepEqual(argsOf(b.calls, 'inlineEdit.discardOneTitle'), { path: 'src/dirty.ts' });
  // With two dirty tabs the subject does decide which one the sentence names.
  const both = run('innermost', {
    ids: ['one', 'two'],
    subject: tab('two'),
    dirtyTabs: [tab('one'), tab('two')],
  });
  assert.deepEqual(argsOf(both.calls, 'inlineEdit.discardOneTitle'), { path: 'src/two.ts' });
});

/* ---------------------------------------------------------------------------
 * The bulk lanes: one intent, one dialog, an honest count.
 * ------------------------------------------------------------------------- */

test('a bulk close raises exactly ONE dialog that counts every dirty tab and names them all', () => {
  const ids = ['t1', 'clean', 't2'];
  const r = run('tab-others', { ids, dirtyTabs: [tab('t1'), tab('t2')] });
  assert.equal(r.outcome, 'cancelled');
  // Four dialogs for one 「Close Other Tabs」 would train the same reflex a free
  // dialog does — one prompt per intent, never one per file.
  assert.equal(r.prompts.length, 1);
  const title = argsOf(r.calls, 'inlineEdit.discardManyTitle');
  assert.deepEqual(title, { count: 2 });
  assert.equal(typeof title?.count, 'number', 'plural selection needs a number, not a numeric string');
  // en-US two-item join, measured on this Node.
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardManyBody'), {
    count: 2,
    paths: 'src/t1.ts and src/t2.ts',
  });
  // The yes closes the whole resolved set — the clean tabs included, in order.
  r.prompts[0].onOk();
  assert.deepEqual(r.confirmed, [ids]);
});

test('names past the cap are counted, never dropped: the body admits what it could not show', () => {
  const overflow = 2;
  const keep = Array.from({ length: DISCARD_PATHS_NAMED }, (_, i) => tab(`keep${i}`));
  const beyond = Array.from({ length: overflow }, (_, i) => tab(`beyond${i}`));
  const dirty = [...keep, ...beyond];
  const ids = dirty.map((t) => t.id);
  const r = run('tab-all', { ids, dirtyTabs: dirty });
  assert.equal(r.prompts.length, 1);
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardManyTitle'), { count: DISCARD_PATHS_NAMED + overflow });
  const more = argsOf(r.calls, 'inlineEdit.discardMore');
  assert.deepEqual(more, { count: overflow }, 'the remainder is a number the user is told, not a silent omission');
  const body = argsOf(r.calls, 'inlineEdit.discardManyBody');
  assert.equal(body?.count, DISCARD_PATHS_NAMED + overflow);
  const paths = String(body?.paths);
  for (const t of keep) assert.ok(paths.includes(t.path), `${t.path} should be named`);
  for (const t of beyond) assert.ok(!paths.includes(t.path), `${t.path} is past the cap and must not crowd the dialog`);
  assert.ok(paths.includes('inlineEdit.discardMore'), 'the body must say names are missing');
});

test('a bulk request over exactly one dirty file uses the sentence that can name it', () => {
  // 「Close All Tabs」 with one unsaved tab: counting one is vaguer than naming it,
  // and naming it is the whole point of asking.
  const r = run('tab-all', { ids: ['a', 'b', 'c'], dirtyTabs: [tab('b')] });
  assert.equal(r.prompts.length, 1);
  assert.equal(r.prompts[0].title, 'inlineEdit.discardOneTitle:{"path":"src/b.ts"}');
  assert.equal(r.calls.some((call) => call.key === 'inlineEdit.discardManyTitle'), false);
  r.prompts[0].onOk();
  assert.deepEqual(r.confirmed, [['a', 'b', 'c']], 'the single sentence still closes the bulk set it was asked to');
});

/* ---------------------------------------------------------------------------
 * Dirtiness is read out of `dirtyTabs ∩ ids` and nothing else.
 * ------------------------------------------------------------------------- */

test('a dirty tab outside the closed set prompts nothing — neither single nor bulk', () => {
  const single = run('tab-close-button', { ids: ['clean'], dirtyTabs: [tab('elsewhere')] });
  assert.equal(single.outcome, 'closed');
  assert.equal(single.prompts.length, 0);
  assert.deepEqual(single.confirmed, [['clean']]);
  const bulk = run('tab-others', { ids: ['c1', 'c2'], dirtyTabs: [tab('elsewhere')] });
  assert.equal(bulk.outcome, 'closed');
  assert.equal(bulk.prompts.length, 0);
});

test('the body names only the dirty tabs inside the closed set — a tab leaving by another door is not on trial here', () => {
  const inSet = tab('inside');
  const outside = tab('outside');
  const r = run('tab-all', { ids: [inSet.id, 'clean'], dirtyTabs: [inSet, outside] });
  // Two dirty tabs exist; only the one in `ids` may be counted or named, or the
  // prompt would claim a loss the close does not cause. The in-set count of one
  // also means the naming sentence wins, and it names the in-set file only.
  assert.equal(r.calls.some((call) => call.key === 'inlineEdit.discardManyBody'), false, 'the outside tab must not push this into the many-body sentence');
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardOneTitle'), { path: 'src/inside.ts' });
  assert.equal(r.prompts[0].title, 'inlineEdit.discardOneTitle:{"path":"src/inside.ts"}');
});

test('named paths follow dirtyTabs strip order, not the order ids were resolved in', () => {
  // `dirtyTabs` is documented as "in strip order — the order the names are
  // listed in"; a body listing them in resolution order would mispoint the
  // reader at the wrong first file.
  const second = tab('second');
  const first = tab('first');
  const r = run('tab-others', { ids: [first.id, second.id], dirtyTabs: [second, first] });
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardManyBody'), {
    count: 2,
    paths: 'src/second.ts and src/first.ts',
  });
});

/* ---------------------------------------------------------------------------
 * Repository lanes: the session is at stake, so the answer is a refusal.
 * ------------------------------------------------------------------------- */

test('a repository close is refused on an unsaved tab even when it never resolved into ids', () => {
  // The tab set can be empty and the request still destroys the engine session,
  // which is the whole reason `scopeRepo` exists as an input.
  const r = run('repo-all', { ids: [], dirtyTabs: [tab('ghost')], scopeRepo: 'r1' });
  assert.equal(r.outcome, 'guarded');
  assert.equal(r.prompts.length, 0, 'a discard prompt over a repo close would be a lie; the answer is a refusal');
  assert.equal(r.confirmed.length, 0);
  assert.equal(guardedReasonKey(), 'inlineEdit.blockRepoDirty', 'the refusal must carry the key whose copy names the next step');
});

test('a repository close with no unsaved tab in ITS repo proceeds — other repos do not hold it hostage', () => {
  const otherRepo = run('repo-close', { ids: ['t1'], dirtyTabs: [tab('dirty', 'r2')], scopeRepo: 'r1' });
  assert.equal(otherRepo.outcome, 'closed');
  assert.deepEqual(otherRepo.confirmed, [['t1']]);
  // No resolved repo (null scope) matches no dirty tab's repoId either.
  const unscoped = run('repo-others', { ids: ['t2'], dirtyTabs: [tab('dirty', 'r2')], scopeRepo: null });
  assert.equal(unscoped.outcome, 'closed');
  assert.deepEqual(unscoped.confirmed, [['t2']]);
});

/* ---------------------------------------------------------------------------
 * Repository lanes over several sessions at once (`scopeRepos`).
 * ------------------------------------------------------------------------- */

test('a dirty tab in a repository named only by scopeRepos refuses the close', () => {
  // 「Close Right」 / 「Close Other Tabs」 / 「Close All」 over the repository
  // strip destroy several sessions at once; a refusal aimed at the singular
  // scope alone would let them discard a file in a session the user never
  // clicked on. The singular field deliberately names a CLEAN repository: the
  // union is what must be consulted, never the first field the caller filled.
  const r = run('repo-others', {
    ids: ['t1'],
    dirtyTabs: [tab('dirty', 'r2')],
    scopeRepo: 'r1',
    scopeRepos: ['r1', 'r2'],
  });
  assert.equal(r.outcome, 'guarded', 'a dirty tab in ANY destroyed session is a refusal');
  assert.equal(r.prompts.length, 0, 'several sessions at once do not earn a bigger prompt; they earn the same refusal');
  assert.equal(r.confirmed.length, 0, 'a refusal destroys no session — the sweep is all-or-nothing, the clean ones included');
});

test('scopeRepo and scopeRepos are read as a union, in either direction', () => {
  // Dirty repository named only by the singular field, list full of clean ones:
  // still a refusal. A caller that fills both fields on purpose must not be
  // able to hide a session from the check by choosing which field names it.
  const singular = run('repo-all', {
    ids: [],
    dirtyTabs: [tab('dirty', 'r1')],
    scopeRepo: 'r1',
    scopeRepos: ['r2', 'r3'],
  });
  assert.equal(singular.outcome, 'guarded');
  assert.equal(singular.confirmed.length, 0);
  // The same facts with the dirty repository dropped from BOTH fields: nothing
  // at stake inside the destroyed union, so the close proceeds — a repo-level
  // lane does not prompt, and a dirty file outside the scope does not hold the
  // sweep hostage either (the counterpart of the single-scope test above).
  const outside = run('repo-all', { ids: ['t9'], dirtyTabs: [tab('dirty', 'r1')], scopeRepos: ['r2', 'r3'] });
  assert.equal(outside.outcome, 'closed');
  assert.deepEqual(outside.confirmed, [['t9']]);
});

test('an empty or absent scopeRepos keeps every single-repository answer unchanged', () => {
  // The plural field was added later and must not move a caller that does not
  // use it: the same three decisions the singular field alone produced before
  // it existed, here with `[]`/`null` where the caller passes nothing. Breaks
  // the day an empty list is read as "every repository" instead of "no
  // additional one" — that reading would refuse every repository close whose
  // strip happens to contain a dirty tab anywhere.
  const dirty = run('repo-close', { ids: ['t1'], dirtyTabs: [tab('dirty')], scopeRepo: 'r1', scopeRepos: [] });
  assert.equal(dirty.outcome, 'guarded');
  const clean = run('repo-close', { ids: ['t1'], dirtyTabs: [tab('dirty', 'r2')], scopeRepo: 'r1', scopeRepos: [] });
  assert.equal(clean.outcome, 'closed');
  assert.deepEqual(clean.confirmed, [['t1']]);
  const unscoped = run('repo-after', { ids: ['t2'], dirtyTabs: [tab('dirty')], scopeRepo: null, scopeRepos: null });
  assert.equal(unscoped.outcome, 'closed');
  assert.deepEqual(unscoped.confirmed, [['t2']]);
});

test('scopeRepos is a repository-scope fact — a tab-level close stays a prompt about its own set', () => {
  // The union is read by the `'never'` branch only. A bulk tab close that
  // happens to carry scope fields must still prompt over `dirtyTabs ∩ ids` and
  // name nothing outside it: naming a file this close does not destroy would
  // make the prompt claim a loss it does not cause.
  const r = run('tab-others', {
    ids: ['t1'],
    dirtyTabs: [tab('t1'), tab('elsewhere', 'r2')],
    scopeRepo: 'r1',
    scopeRepos: ['r1', 'r2', 'r3'],
  });
  assert.equal(r.outcome, 'cancelled', 'a tab close may be answered with a discard prompt even while other sessions hold unsaved text');
  assert.equal(r.prompts.length, 1);
  assert.deepEqual(argsOf(r.calls, 'inlineEdit.discardOneTitle'), { path: 'src/t1.ts' });
  assert.equal(r.calls.some((call) => call.key === 'inlineEdit.discardManyTitle'), false, 'the scoped dirty tab outside ids must not push this into the counting sentence');
});

/* ---------------------------------------------------------------------------
 * The policy table, pinned over the whole request vocabulary.
 * ------------------------------------------------------------------------- */

/**
 * Every lane `CloseRequest` can name, with the guard kind it must map to.
 * `Record<CloseRequest, …>` means a new lane added to the union is a type
 * error until it gets a row here — the promise in `editGuard`'s comment that
 * "adding a close lane means adding one row", enforced from the test side too.
 */
const EXPECTED_POLICY: Record<CloseRequest, 'one' | 'many' | 'repo'> = {
  'tab-close-button': 'one',
  'tab-middle': 'one',
  'tab-menu': 'one',
  'tab-self': 'one',
  'innermost': 'one',
  'palette-close-tab': 'one',
  'tab-others': 'many',
  'tab-all': 'many',
  'repo-close': 'repo',
  'repo-others': 'repo',
  'repo-after': 'repo',
  'repo-all': 'repo',
};

test('every close lane is classified — a new lane cannot join without a decision', () => {
  for (const [request, expected] of Object.entries(EXPECTED_POLICY) as [CloseRequest, 'one' | 'many' | 'repo'][]) {
    assert.equal(isRepositoryClose(request), expected === 'repo', `${request}: isRepositoryClose disagrees with the table`);

    // One dirty tab in scope: repo lanes refuse; everything else prompts once
    // (both single and bulk collapse to the naming sentence at a count of one).
    const one = run(request, { ids: ['t1'], dirtyTabs: [tab('t1')], scopeRepo: 'r1' });
    if (expected === 'repo') {
      assert.equal(one.outcome, 'guarded', `${request}: a repo lane must refuse, not prompt`);
      assert.equal(one.prompts.length, 0, `${request}: refused means no dialog`);
      assert.equal(one.confirmed.length, 0, `${request}: refused means nothing closed`);
    } else {
      assert.equal(one.outcome, 'cancelled', `${request}: a dirty tab must not close unasked`);
      assert.equal(one.prompts.length, 1, `${request}: exactly one dialog per intent`);
    }

    // Two dirty tabs is where 'one' and 'many' part ways: the single lanes keep
    // naming one file, the bulk lanes switch to the counting sentence.
    const two = run(request, { ids: ['t1', 't2'], dirtyTabs: [tab('t1'), tab('t2')], scopeRepo: 'r1' });
    const titled = two.calls.find((call) => call.key.startsWith('inlineEdit.discardManyTitle'));
    if (expected === 'many') {
      assert.ok(titled, `${request}: a bulk lane must count, not pick a file`);
    } else {
      assert.equal(titled, undefined, `${request}: a single-tab lane may not close the second file behind one sentence`);
      assert.equal(two.outcome, expected === 'repo' ? 'guarded' : 'cancelled');
    }
  }
});

/* ---------------------------------------------------------------------------
 * joinPaths: the sentence inside the dialog must not be able to crash.
 * ------------------------------------------------------------------------- */

test('joinPaths uses Intl.ListFormat — the exact en-US strings this Node produces are pinned', () => {
  // Measured on this environment's Node (Oxford comma included); they are
  // checked in as the *contract of this platform*, so an ICU surprise fails.
  assert.equal(joinPaths(['src/a.ts', 'src/b.ts'], 'en-US'), 'src/a.ts and src/b.ts');
  assert.equal(joinPaths(['src/a.ts', 'src/b.ts', 'src/c.ts'], 'en-US'), 'src/a.ts, src/b.ts, and src/c.ts');
  assert.equal(joinPaths(['src/only.ts'], 'en-US'), 'src/only.ts');
  assert.equal(joinPaths([], 'en-US'), '');
  // Empty names are filtered before formatting — a blank must not become a
  // phantom item in a sentence that is asking permission to delete.
  assert.equal(joinPaths(['src/a.ts', '', 'src/b.ts'], 'en-US'), 'src/a.ts and src/b.ts');
});

test('without Intl.ListFormat the join falls back to a comma list instead of crashing the dialog', () => {
  // Simulates the older-WebView2 case `editGuard` names: the fallback exists
  // because a throw inside a data-loss prompt is strictly worse than an ugly
  // list. `Intl.ListFormat` is a configurable own property, so it can really
  // be removed and restored — no faked coverage here.
  const original = Object.getOwnPropertyDescriptor(Intl, 'ListFormat');
  assert.ok(original?.configurable, 'Intl.ListFormat must be deletable for this test to prove anything');
  try {
    delete (Intl as unknown as { ListFormat?: unknown }).ListFormat;
    assert.equal((Intl as unknown as { ListFormat?: unknown }).ListFormat, undefined, 'the probe did not actually go away');
    assert.equal(joinPaths(['src/a.ts', 'src/b.ts'], 'en-US'), 'src/a.ts, src/b.ts');
    assert.equal(joinPaths(['src/only.ts'], 'en-US'), 'src/only.ts');
    assert.equal(joinPaths([], 'en-US'), '');
  } finally {
    if (original) Object.defineProperty(Intl, 'ListFormat', original);
  }
  // Restored, so the rest of the file (and this file alone owns no shared
  // state beyond this) sees the formatter again.
  assert.equal(joinPaths(['src/a.ts', 'src/b.ts'], 'en-US'), 'src/a.ts and src/b.ts');
});

test('the guard passes the translate function its own locale down to the join', () => {
  // `localeOf(translate)` is the seam: without it the sentence comes from one
  // locale and its embedded list from another. With no `language` reported the
  // join silently uses the platform default, which no test here pins (that is
  // the honest scope: the reported-locale path is covered, the absent-locale
  // path only has to not crash — see the fallback test for its guarantee).
  const r = run('tab-others', { ids: ['a', 'b'], dirtyTabs: [tab('a'), tab('b')] }, 'en-US');
  const body = argsOf(r.calls, 'inlineEdit.discardManyBody');
  assert.equal(String(body?.paths), 'src/a.ts and src/b.ts', 'the list inside the sentence joined in the reader locale');
});

/* ---------------------------------------------------------------------------
 * The cap is borrowed, not restated.
 * ------------------------------------------------------------------------- */

test('the named-path cap is UPDATE_REPORT_MAX_ROWS itself, not a copy of its value', () => {
  // `editGuard` re-exports the update report's row window deliberately (a
  // confirm dialog is the same "name the rows, then admit there are others"
  // shape). Pinning the identity relationship means retuning one panel moves
  // the other on purpose, never by drift of a hardcoded 5.
  assert.equal(DISCARD_PATHS_NAMED, UPDATE_REPORT_MAX_ROWS);
});
