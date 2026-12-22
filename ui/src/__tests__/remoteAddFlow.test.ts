/**
 * Contract tests for the add-remote-then-fetch announcement (DESIGN.md D52④
 * 「两件事两句话」). The config write and the network read are two results; a
 * refused fetch must never read as "adding failed", because the remote IS in
 * the config and the wrong sentence sends the user to fix what is not broken.
 *
 * All headline assertions run through an identity `t` (returns the key), so
 * they pin WHICH sentence is chosen without depending on any locale's wording.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import {
  AFTER_ADD_PROBLEM_NOTICE_SECONDS,
  afterAddFetchErrorNotice,
  afterAddFetchNotice,
} from '../lib/remoteAddFlow';

/** Identity translation: the returned string IS the key, so key identity is assertable. */
const t = (key: string): string => key;

/**
 * The engine's own fetch summary — must never surface as the problem headline.
 * Spelled exactly as `domain/sync.rs:147` mints it: the point of this fixture is
 * that the real sentence users would otherwise see is the one being replaced.
 */
const ENGINE_HEADLINE = 'fetch.partial';

test('a completed fetch keeps the engine headline and takes the green branch', () => {
  // Nothing contradicts the add, so the engine's own sentence is the honest one;
  // RemotesManagerDialog.tsx:119 branches on notice.ok for message.success.
  const notice = afterAddFetchNotice({ headline: ENGINE_HEADLINE, details: [] }, true, 'origin', t);
  assert.equal(notice.ok, true, 'complete fetch is the ok branch');
  assert.equal(notice.headline, ENGINE_HEADLINE, 'the engine sentence survives untouched on the clean path');
});

test('an incomplete fetch says "added, only the fetch failed" — never the engine fetch-only headline, never "adding failed"', () => {
  // D52④ registers the engine sentence as the confusion source: it describes
  // the fetch alone and would omit that the config write survived. The split
  // sentence is an app-side key carrying the remote name.
  const details = [`${ENGINE_HEADLINE}:origin`];
  const seen: { key: string; options?: Record<string, unknown> }[] = [];
  const capture = (key: string, options?: Record<string, unknown>) => {
    seen.push({ key, options });
    return key;
  };
  const notice = afterAddFetchNotice({ headline: ENGINE_HEADLINE, details }, false, 'upstream', capture);
  // Discriminant-narrow on `ok === false` (not `!ok`): `details` exists on the
  // problem arm only, and that absence IS the green-vs-warning branch.
  assert.equal(notice.ok, false, 'an incomplete fetch can never render as an unqualified success');
  if (notice.ok === true) {
    throw new Error(`incomplete fetch returned the ok arm: ${JSON.stringify(notice)}`);
  }
  assert.equal(notice.headline, 'remotes.addedFetchFailed', 'the split sentence key');
  assert.deepEqual(seen, [{ key: 'remotes.addedFetchFailed', options: { name: 'upstream' } }], 'the sentence interpolates the remote the user just added');
  assert.notEqual(notice.headline, ENGINE_HEADLINE, 'the engine fetch-only headline is the registered D52 confusion source, pinned out');
  assert.deepEqual(notice.details, details, 'the problem sentence names the remotes fetchReportLines already labelled');
});

test("the ok/problem split keys off completeness so the dialog's green-vs-warning branch cannot disagree with the report", () => {
  // complete:true produces no details field at all (nothing to act on);
  // complete:false carries the caller's non-empty detail lines (the caller
  // computes them with fetchIsComplete/fetchReportLines — one reading of the DTO).
  const ok = afterAddFetchNotice({ headline: ENGINE_HEADLINE, details: [] }, true, 'origin', t);
  assert.equal('details' in ok, false, 'the ok notice has no details — the green branch shows only the headline');
  const bad = afterAddFetchNotice({ headline: ENGINE_HEADLINE, details: ['origin unreachable'] }, false, 'origin', t);
  if (bad.ok === true) {
    throw new Error(`problem path lost its details: ${JSON.stringify(bad)}`);
  }
  assert.ok(bad.details.length > 0, `problem notice must carry non-empty details, got ${JSON.stringify(bad.details)}`);
});

test('a fetch that threw still gets the split sentence plus the loud engine key, not a blank or an optimistic line', () => {
  // The other failure channel (ApiError before the run started): details use
  // the t(key, {defaultValue:key}) idiom, so an untranslatable refusal shows
  // the raw key rather than swallowing the diagnosis (remoteAddFlow.ts:76-81).
  const notice = afterAddFetchErrorNotice('origin', 'error.git_not_found', t);
  assert.equal(notice.ok, false, 'a thrown fetch is always the problem branch');
  assert.equal(notice.headline, 'remotes.addedFetchFailed', 'the add survived regardless of how the fetch failed');
  assert.deepEqual(notice.details, ['error.git_not_found'], 'the engine key rides through verbatim as the single detail line');
});

test('the notice duration is 0 because the sentence names a remote to act on, and its cited source still says 0', () => {
  // AntD's 4.5s default expires mid-read; an actionable notice stays until
  // dismissed. The module cites lib/fetchOps.tsx's PROBLEM_NOTICE_SECONDS as
  // its source — re-read the source here so the citation cannot rot into a
  // coincidence (if fetchOps ever changes its mind, this fails and the two
  // constants get reconciled on purpose, not by drift).
  assert.equal(AFTER_ADD_PROBLEM_NOTICE_SECONDS, 0, 'problem notice must not auto-dismiss');
  const fetchOps = fs.readFileSync(path.resolve(import.meta.dirname, '../lib/fetchOps.tsx'), 'utf8');
  assert.match(fetchOps, /const PROBLEM_NOTICE_SECONDS = 0;/, 'the cited source constant moved away from 0 — reconcile remoteAddFlow.AFTER_ADD_PROBLEM_NOTICE_SECONDS with it');
});
