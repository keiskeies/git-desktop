/**
 * Unit tests for the split add→fetch announcement (DESIGN.md D52④) plus
 * structural guards for the two remote entry points (§3.1/§3.2 of the EE1
 * brief).
 *
 * The pure half is what decides the product rules, so it is what gets asserted
 * as behaviour: the fetch-half headline on a problem MUST be the split
 * sentence (the add survived), never the engine's fetch-only summary and never
 * an 「adding failed」 wording; a clean fetch MUST keep the engine sentence.
 *
 * Note why `remoteAddFlow` takes `{ headline, details }` + `complete` instead
 * of the raw DTO: computing them lives in lib/fetchOps.tsx, and the test
 * loader compiles sources with esbuild's plain `ts` loader
 * (scripts/test-loader.mjs:43), which cannot parse JSX — importing fetchOps
 * from a unit test would not even load. The dialog wires the two together
 * (RemotesManagerDialog's fetchNewRemote), and the wiring itself is guarded
 * structurally below, in the fs/regex idiom of
 * src/__tests__/statusbar-menus.test.ts.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  AFTER_ADD_PROBLEM_NOTICE_SECONDS,
  afterAddFetchErrorNotice,
  afterAddFetchNotice,
} from '../remoteAddFlow';

const src = path.resolve(import.meta.dirname, '../..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const remotesDialog = read('components', 'remote', 'RemotesManagerDialog.tsx');
const pushDialog = read('components', 'sync', 'PushDialog.tsx');

/** Translation stub that renders `key{params}` so tests can see which key was used. */
function makeT() {
  const calls: { key: string; options?: Record<string, unknown> }[] = [];
  const t = (key: string, options?: Record<string, unknown>) => {
    calls.push({ key, options });
    const name = options && 'name' in options ? `:${String(options.name)}` : '';
    return `${key}${name}`;
  };
  return { t, calls };
}

test('a complete fetch keeps the engine sentence and reports success', () => {
  const { t } = makeT();
  // The sentinels below stand for the ALREADY-translated lines `fetchReportLines`
  // returns at runtime, so they are plain words: a quoted dotted literal in a
  // source file is read as a translation key by scripts/check-i18n.mjs and
  // would be demanded in both locales.
  const notice = afterAddFetchNotice(
    { headline: 'engine summary sentence', details: [] },
    true,
    'origin',
    t,
  );
  assert.equal(notice.ok, true);
  // The engine's sentence passes through untouched — no UI-side rewording of
  // a run the engine called clean.
  assert.equal(notice.headline, 'engine summary sentence');
  assert.ok(!notice.headline.includes('addedFetchFailed'));
});

test('a failed remote turns the fetch half into the split sentence', () => {
  const { t } = makeT();
  const notice = afterAddFetchNotice(
    {
      headline: 'engine some-failed sentence',
      details: ['failed remotes line: origin'],
    },
    false,
    'origin',
    t,
  );
  assert.equal(notice.ok, false);
  if (notice.ok) throw new Error('a failed remote must not report ok');
  // D52④: the headline says the ADD survived — the engine fetch sentence alone
  // would read as a plain failure and imply the config write went with it.
  assert.equal(notice.headline, 'remotes.addedFetchFailed:origin');
  // The engine's which-remotes details are kept verbatim beside it.
  assert.deepEqual(notice.details, ['failed remotes line: origin']);
});

test('an unreached (remaining) remote is a problem, not a clean done', () => {
  const { t } = makeT();
  const notice = afterAddFetchNotice(
    { headline: 'engine interrupted sentence', details: ['unreached remotes line: fork'] },
    false,
    'origin',
    t,
  );
  assert.equal(notice.ok, false);
  if (notice.ok) throw new Error('an unreached remote must not report ok');
  assert.equal(notice.headline, 'remotes.addedFetchFailed:origin');
  assert.deepEqual(notice.details, ['unreached remotes line: fork']);
});

test('the thrown-fetch channel states the split sentence plus the loud engine key', () => {
  const { t, calls } = makeT();
  // A real engine messageKey (authOps.ts:14), so the literal survives the
  // i18n gate while still standing for "whatever the throw carried".
  const notice = afterAddFetchErrorNotice('origin', 'fetch.auth_failed', t);
  assert.equal(notice.ok, false);
  assert.equal(notice.headline, 'remotes.addedFetchFailed:origin');
  assert.deepEqual(notice.details, ['fetch.auth_failed']);
  // The engine key goes through the loud-fallback idiom: the same t call must
  // carry `defaultValue` equal to the key, so an untranslated refusal shows
  // the raw key instead of a blank line.
  const detailCall = calls.find((call) => call.key === 'fetch.auth_failed');
  assert.deepEqual(detailCall?.options, { defaultValue: 'fetch.auth_failed' });
});

test('the problem notice stays on screen until dismissed, like every fetch problem notice', () => {
  // Same choice as PROBLEM_NOTICE_SECONDS (fetchOps.tsx:23): this notice names
  // a remote the user has to act on, so it must not expire mid-read.
  assert.equal(AFTER_ADD_PROBLEM_NOTICE_SECONDS, 0);
});

test('adding a remote keeps exactly one implementation: the manager dialog', () => {
  // D52③ — the Push empty state links to the manager, it does not grow its own
  // add form. A `type: 'addRemote'` dispatch appearing in PushDialog.tsx would
  // be a second add path starting there.
  assert.match(remotesDialog, /type: 'addRemote'/);
  assert.ok(!pushDialog.includes("type: 'addRemote'"), 'PushDialog grew a second add-remote dispatch');
});

test('the no-remote Push empty state opens the existing remotes dialog through the single slot', () => {
  assert.match(pushDialog, /openDialog\(\{ kind: 'remotes' \}\)/);
  // And it is the no-remote branch that does it — not an unconditional button.
  assert.match(pushDialog, /remotes\.length === 0 \? \(\s*<div data-enter-skip>/);
});

test('the post-add fetch defaults to off and re-defaults on every dialog open', () => {
  // D52④ pins the default: a network round trip must be a promise made
  // deliberately before the add click, never the dialog's quiet assumption.
  assert.match(remotesDialog, /const \[fetchAfterAdd, setFetchAfterAdd\] = useState\(false\)/);
  // The reset lives in the `open` effect, so reopening the dialog starts from
  // the default rather than from last session's choice.
  const openEffect = remotesDialog.slice(
    remotesDialog.indexOf('useEffect(() => {'),
    remotesDialog.indexOf('const afterMutation'),
  );
  assert.match(openEffect, /setFetchAfterAdd\(false\)/);
});

test('an in-flight fetch has its own indicator and never rides the mutation lock', () => {
  // The brief's hard rule: 「Fetch 进行中要有明确的进行中态，且不得阻塞对话框关闭」.
  // Structurally that means the spinner state (`fetchingName`) is separate
  // from `busy` (which disables the mutating controls), and the Modal keeps a
  // plain onCancel instead of AntD's confirmLoading spinner.
  assert.match(remotesDialog, /const \[fetchingName, setFetchingName\] = useState<string \| null>\(null\)/);
  assert.match(remotesDialog, /role="status"/);
  assert.match(remotesDialog, /t\('remotes\.fetching'/);
  assert.ok(!remotesDialog.includes('confirmLoading'), 'Modal blocks closing while the fetch runs');
  // The fetch must not be awaited inside addRemote — addRemote finishes with
  // the config write, the fetch reports on its own schedule.
  assert.match(remotesDialog, /if \(fetchAfter\) fetchNewRemote\(addedName\);/);
});
