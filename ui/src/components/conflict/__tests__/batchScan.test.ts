/**
 * Contract guards for DESIGN.md 登记项 ⑥ 「批量解决简单冲突」 — the batch scan
 * panel's honesty properties, pinned on the pure builders exported by
 * BatchScanDialog.tsx (the blankMenu.test.ts way: no DOM in this harness).
 *
 * What each test defends:
 * 1. the panel dispatches exactly the read command and nothing else — no
 *    `saveResolution`/`editConflicts` is even reachable from the scan flow;
 * 2. header numbers come from the engine's `totals` only, and the truncation
 *    copy appears exactly when `filesTruncated` says so;
 * 3. every refusal/skip/audience arm maps to its exact catalog key — an
 *    unmapped engine arm cannot render as a silent blank.
 * Copy is an IDENTITY table of real catalog keys, so the test pins WHICH KEY
 * each row prints without restating prose; check-i18n proves the keys exist
 * in both locales.
 */
import '../../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  audienceToken,
  batchScanCommand,
  batchScanEmpty,
  batchScanHeadline,
  classBadge,
  previewToken,
  refusalToken,
  regionToken,
  resolutionToken,
  runBatchScan,
  skipToken,
  tallyToken,
} from '../BatchScanDialog';
import type {
  BlockPreviewDto,
  ConflictScanCandidateDto,
  ConflictScanDto,
  ConflictScanFileDto,
  ConflictScanRefusalDto,
  ConflictScanSkippedDto,
  ConflictSkipReasonDto,
  RepoCommand,
} from '../../../api/types';

const REGION = { block: 2, start: 41, end: 57 };

function candidate(overrides: Partial<ConflictScanCandidateDto> = {}): ConflictScanCandidateDto {
  return {
    region: REGION,
    class: { type: 'simple_both_sides' },
    resolution: 'both',
    preview: {
      resolved: ['a', 'b'],
      beforeLines: 16,
      afterLines: 2,
      resolvedLines: 2,
      previewTruncated: false,
    },
    ...overrides,
  };
}

function skipped(reason: ConflictSkipReasonDto, audience: 'human' | 'batch_button' | 'refused'): ConflictScanSkippedDto {
  return { region: REGION, class: { type: 'conflicting' }, reason, audience };
}

function scan(overrides: Partial<ConflictScanDto> = {}): ConflictScanDto {
  return {
    notApplied: 'sealed',
    files: [],
    totals: {
      filesScanned: 0,
      filesUnreadable: 0,
      filesWithCandidates: 0,
      candidateBlocks: 0,
      skippedBlocks: 0,
    },
    conflictedFilesTotal: 0,
    filesTruncated: false,
    ...overrides,
  };
}

test('the scan flow dispatches only conflictScanBatch — no write command is reachable', async () => {
  const dispatched: RepoCommand[] = [];
  const answer = scan({ totals: { ...scan().totals, candidateBlocks: 1 } });
  const result = await runBatchScan('repo-1', async (command) => {
    dispatched.push(command);
    return answer;
  });

  assert.equal(dispatched.length, 1);
  assert.equal(dispatched[0].type, 'conflictScanBatch');
  assert.deepEqual(dispatched[0], { type: 'conflictScanBatch', repoId: 'repo-1' });
  // Whole-repo scope: the command must NOT carry a scopePaths key at all —
  // an explicit null would be a different engine call than an absent field.
  assert.equal('scopePaths' in dispatched[0], false);
  // The panel's union of possible dispatches is this one builder:
  assert.deepEqual(batchScanCommand('repo-1'), { type: 'conflictScanBatch', repoId: 'repo-1' });
  // Nothing named like a write lane ever leaves the flow.
  for (const command of dispatched) {
    assert.equal(/save|edit|resolve|stage|commit/i.test(command.type), false);
  }
  assert.equal(result, answer);
});

test('headline numbers ride totals alone and never recount files', () => {
  // Two rendered candidates, but the engine's totals say 250 across 90 files.
  // A UI that recounted `files` would print "2" — reading as a lie about the
  // repository. The summary params must equal the totals verbatim.
  const rows: ConflictScanFileDto[] = [
    { type: 'scanned', path: 'a.ts', style: 'merge', candidates: [candidate(), candidate()], skipped: [] },
  ];
  const headline = batchScanHeadline(
    scan({
      files: rows,
      totals: {
        filesScanned: 90,
        filesUnreadable: 3,
        filesWithCandidates: 90,
        candidateBlocks: 250,
        skippedBlocks: 12,
      },
      conflictedFilesTotal: 93,
    }),
  );
  assert.equal(headline.seal.key, 'conflict.batchScanSeal');
  assert.equal(headline.summary.key, 'conflict.batchScanSummary');
  assert.deepEqual(headline.summary.params, { candidates: 250, files: 90, skipped: 12 });
  assert.equal(headline.truncated, undefined);
});

test('filesTruncated swaps the truncation copy in, with the cap and the true total', () => {
  const rows: ConflictScanFileDto[] = [
    { type: 'scanned', path: 'a.ts', style: 'merge', candidates: [candidate()], skipped: [] },
  ];
  const truncated = batchScanHeadline(
    scan({
      files: rows,
      totals: {
        filesScanned: 1,
        filesUnreadable: 0,
        filesWithCandidates: 1,
        candidateBlocks: 1,
        skippedBlocks: 0,
      },
      conflictedFilesTotal: 214,
      filesTruncated: true,
    }),
  );
  assert.equal(truncated.truncated?.key, 'conflict.batchScanTruncated');
  assert.deepEqual(truncated.truncated?.params, { max: 1, total: 214 });
  // And the seal never rides along with an "applied" reading: the panel's
  // first line is fixed candidate copy keyed off `notApplied`.
  assert.equal(truncated.seal.key, 'conflict.batchScanSeal');
});

test('every refusal arm maps to its copy; engine-keyed arms pass the engine key through', () => {
  const arms: Array<[ConflictScanRefusalDto, string, Record<string, string | number> | undefined]> = [
    [{ type: 'not_text' }, 'conflict.batchScanRefuseNotText', undefined],
    [{ type: 'not_utf8' }, 'conflict.batchScanRefuseNotUtf8', undefined],
    [{ type: 'lone_cr' }, 'conflict.batchScanRefuseLoneCr', undefined],
    [{ type: 'too_large', size: 9_000_000 }, 'conflict.batchScanRefuseTooLarge', { size: 9_000_000 }],
    [{ type: 'not_file' }, 'conflict.batchScanRefuseNotFile', undefined],
    [{ type: 'missing' }, 'conflict.batchScanRefuseMissing', undefined],
    // These two carry the engine's own localization; the panel must NOT mint
    // a second sentence, it passes the engine's key through verbatim.
    [{ type: 'damaged', messageKey: 'conflict.malformed' }, 'conflict.malformed', undefined],
    [
      { type: 'read_failed', code: 'os-error-5', messageKey: 'engine.readFailed' },
      'engine.readFailed',
      undefined,
    ],
  ];
  for (const [reason, key, params] of arms) {
    const token = refusalToken(reason);
    assert.equal(token.key, key, `refusal ${reason.type}`);
    assert.deepEqual(token.params, params, `refusal params ${reason.type}`);
  }
});

test('skip reasons and audiences are exhaustive key maps, per side where the side matters', () => {
  assert.deepEqual(skipToken({ type: 'conflicting' }), { key: 'conflict.batchScanSkipConflicting' });
  assert.deepEqual(skipToken({ type: 'without_base' }), { key: 'conflict.batchScanSkipWithoutBase' });
  assert.deepEqual(skipToken({ type: 'oracle_refusal' }), { key: 'conflict.batchScanSkipOracle' });
  // The take value rides in the KEY, never as an interpolation — a bare
  // `ours`/`theirs` token would leak English into every other locale.
  assert.deepEqual(skipToken({ type: 'decided_by_batch_lane', take: 'ours' }), {
    key: 'conflict.batchScanSkipDecidedOurs',
  });
  assert.deepEqual(skipToken({ type: 'decided_by_batch_lane', take: 'theirs' }), {
    key: 'conflict.batchScanSkipDecidedTheirs',
  });
  assert.deepEqual(audienceToken('human'), { key: 'conflict.batchScanAudienceHuman' });
  assert.deepEqual(audienceToken('batch_button'), { key: 'conflict.batchScanAudienceBatch' });
  assert.deepEqual(audienceToken('refused'), { key: 'conflict.batchScanAudienceRefused' });
  assert.deepEqual(tallyToken('human', 4), { key: 'conflict.batchScanTallyHuman', params: { count: 4 } });
  assert.deepEqual(resolutionToken('unresolved'), { key: 'conflict.batchScanResolutionUnresolved' });
  // The badge mirrors the editor's side-relative rule: take=ours is the
  // "only ours changed" evidence, so the badge names THEIRS as untouched.
  assert.equal(classBadge({ type: 'non_conflicting', take: 'ours' }).label, 'conflict.classNonConflictingTheirs');
  assert.equal(classBadge({ type: 'non_conflicting', take: 'theirs' }).label, 'conflict.classNonConflictingOurs');
  // Region chip: `[start, end)` 0-based → human 1-based inclusive.
  assert.deepEqual(regionToken({ region: REGION }), {
    key: 'conflict.batchScanRegion',
    params: { start: 42, end: 57 },
  });
});

test('preview truncation copy names shown-vs-total lines, never resolved.length as the total', () => {
  const clipped: BlockPreviewDto = {
    resolved: ['x', 'y', 'z'],
    beforeLines: 9_000,
    afterLines: 5_000,
    resolvedLines: 5_000,
    previewTruncated: true,
  };
  assert.deepEqual(previewToken(clipped), {
    key: 'conflict.batchScanPreviewTruncated',
    params: { max: 3, total: 5_000 },
  });
  const whole: BlockPreviewDto = { ...clipped, previewTruncated: false, resolvedLines: 3 };
  assert.deepEqual(previewToken(whole), {
    key: 'conflict.batchScanLines',
    params: { before: 9_000, after: 5_000 },
  });
});

test('empty states tell the four truths apart, with audience buckets for the all-skipped case', () => {
  const kindOf = (input: ConflictScanDto) => batchScanEmpty(input)?.kind ?? null;
  assert.equal(kindOf(scan()), 'none');
  assert.equal(
    kindOf(
      scan({
        totals: { filesScanned: 0, filesUnreadable: 4, filesWithCandidates: 0, candidateBlocks: 0, skippedBlocks: 0 },
        conflictedFilesTotal: 4,
      }),
    ),
    'allUnreadable',
  );
  assert.equal(
    kindOf(
      scan({
        totals: { filesScanned: 1, filesUnreadable: 0, filesWithCandidates: 0, candidateBlocks: 1, skippedBlocks: 9 },
      }),
    ),
    null,
  );
  const allSkipped = batchScanEmpty(
    scan({
      files: [
        {
          type: 'scanned',
          path: 'a.ts',
          style: 'merge',
          candidates: [],
          skipped: [
            skipped({ type: 'conflicting' }, 'human'),
            skipped({ type: 'without_base' }, 'human'),
            skipped({ type: 'decided_by_batch_lane', take: 'theirs' }, 'batch_button'),
          ],
        },
      ],
      totals: { filesScanned: 1, filesUnreadable: 0, filesWithCandidates: 0, candidateBlocks: 0, skippedBlocks: 3 },
      conflictedFilesTotal: 1,
    }),
  );
  assert.equal(allSkipped?.kind, 'allSkipped');
  if (allSkipped?.kind !== 'allSkipped') assert.fail('expected allSkipped');
  assert.deepEqual(allSkipped.audiences, [
    { key: 'conflict.batchScanTallyHuman', params: { count: 2 } },
    { key: 'conflict.batchScanTallyBatch', params: { count: 1 } },
  ]);
});
