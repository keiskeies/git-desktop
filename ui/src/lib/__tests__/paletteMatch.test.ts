import test from 'node:test';
import assert from 'node:assert/strict';

import { cachedInitials, initialsOf } from '../../i18n/pinyinInitials';
import { matches, MATCH_RANK } from '../paletteMatch';

/**
 * Contract tests for paletteMatch.ts — the ranking the command palette ships
 * (DESIGN.md 2.9.3 「匹配」: 模糊匹配命令名 + 拼音首字母（zh）). The contract
 * under test is the exported docstring: the rank ladder, `fromLabel`'s promise
 * that `ranges` index into `label` (otherwise the UI marks the wrong text), and
 * the tie rule "ties go to the label because its ranges are the ones the UI
 * can honestly highlight". Callers pass a trimmed + lowercased needle
 * (CommandPalette.tsx:339 `query.trim().toLowerCase()`), so tests do the same.
 * pinyin fixtures are locally measured through pinyinInitials.initialsOf
 * (probe evidence noted per test), not from memory.
 */

/** Every range hit must slice back out of the candidate into exactly the needle, ascending and disjoint. */
function assertHonestRanges(ranges: readonly { start: number; end: number }[], text: string, needle: string) {
  assert.ok(ranges.length > 0, 'a non-initials hit carries at least one range');
  const joined = ranges.map((r) => text.slice(r.start, r.end)).join('');
  assert.equal(joined, needle, 'the ranges must slice back to the needle inside the candidate they index');
  if (ranges.length === 1) {
    assert.equal(ranges[0].end - ranges[0].start, needle.length, 'a contiguous hit is one span');
  } else {
    for (const r of ranges) {
      assert.equal(r.end - r.start, 1, 'a subsequence hit is one span per consumed character');
    }
  }
  for (let i = 1; i < ranges.length; i += 1) {
    assert.ok(ranges[i].start >= ranges[i - 1].end, 'ranges are ascending and non-overlapping');
  }
}

test('MATCH_RANK: the ladder the ranking promises, best first', () => {
  assert.deepEqual({ ...MATCH_RANK }, { prefix: 0, word: 1, substring: 2, initials: 3, subsequence: 4 });
});

test('empty query never matches (the component shows registry order then)', () => {
  assert.equal(matches('', 'Stash changes', null, 'stash-save'), null);
});

test('literal ladder on the label: prefix at 0 > word boundary > mid-token substring', () => {
  const label = 'revert last commit';
  const prefix = matches('revert', label, null, 'revert-commit');
  assert.ok(prefix);
  assert.equal(prefix.kind, 'prefix');
  assert.equal(prefix.fromLabel, true);
  assertHonestRanges(prefix.ranges, label, 'revert');

  const word = matches('commit', label, null, '');
  assert.ok(word);
  assert.equal(word.kind, 'word', 'a hit after a space reads as a word start, not a mid-token substring');
  assertHonestRanges(word.ranges, label, 'commit');

  const sub = matches('ommit', label, null, '');
  assert.ok(sub);
  assert.equal(sub.kind, 'substring', 'mid-token hits rank below word starts');
  assert.equal(sub.fromLabel, true);
  assertHonestRanges(sub.ranges, label, 'ommit');
});

test('CJK seam counts as a word boundary (Chinese has no word spaces)', () => {
  const label = '克隆仓库';
  const hit = matches('仓库', label, cachedInitials(label), 'clone');
  assert.ok(hit);
  assert.equal(hit.kind, 'word', 'a hit right after a CJK char counts as a seam — the before-char is non-alphanumeric');
  assert.equal(hit.fromLabel, true);
  assert.equal(label.slice(hit.ranges[0].start, hit.ranges[0].end), '仓库', 'ranges index into label');
});

test('id-only hit carries id-relative ranges and fromLabel=false (the UI must not label-highlight them)', () => {
  // zh label, no Latin text: the literal match can only live in the id. Probe evidence:
  // matches('stash','储藏更改',initials,'stash-save') → { kind:'prefix', fromLabel:false }.
  const label = '储藏更改';
  const id = 'stash-save';
  const hit = matches('stash', label, cachedInitials(label), id);
  assert.ok(hit);
  assert.equal(hit.kind, 'prefix');
  assert.equal(hit.fromLabel, false);
  const range = hit.ranges[0];
  assert.equal(id.slice(range.start, range.end), 'stash', 'ranges index into the id');
  assert.notEqual(label.slice(range.start, range.end), 'stash', 'slicing the same range out of the label is NOT the needle — marking the label with these ranges would mark the wrong text');
});

test('ties between label and id routes go to the label (its ranges are the honestly highlightable ones)', () => {
  // Fixture check: both routes hit at a word seam (same rank). Probe evidence:
  // initialsOf('新建 branch') === 'xjbranch' — the initials carry no 'branch' literal.
  const label = '新建 branch';
  const id = 'new.branch';
  const needle = 'branch';
  assert.equal(label.slice(3, 9), needle);
  assert.equal(id.indexOf(needle), 4);
  assert.ok(!/[a-z0-9]/i.test(id[3]), 'the id hit is also a word hit — same rank, real tie');
  const hit = matches(needle, label, cachedInitials(label), id);
  assert.ok(hit);
  assert.equal(hit.kind, 'word');
  assert.equal(hit.fromLabel, true, 'equal rank must keep the label route — `consider` replaces only on strictly better rank');
  assert.deepEqual(hit.ranges, [{ start: 3, end: 9 }]);
});

test('both label and id start with the needle: label still wins the tie', () => {
  const hit = matches('stash', 'stash changes', cachedInitials('stash changes'), 'stash-save');
  assert.ok(hit);
  assert.equal(hit.kind, 'prefix');
  assert.equal(hit.fromLabel, true);
  assertHonestRanges(hit.ranges, 'stash changes', 'stash');
});

test('a contiguous id hit beats a scattered label hit (rank decides before ownership)', () => {
  // Label 'commit changes' cannot substring-match 'stash'; only the id contains it.
  const hit = matches('stash', 'commit changes', cachedInitials('commit changes'), 'stash-files');
  assert.ok(hit);
  assert.equal(hit.kind, 'prefix');
  assert.equal(hit.fromLabel, false, 'the id owns the only honest range set here');
  assertHonestRanges(hit.ranges, 'stash-files', 'stash');
});

test('subsequence is the last resort: one span per char, ascending, label considered first on ties', () => {
  // Probe evidence: matches('sah','stash') → spans 0,2,4 (s-a-h in order inside s-t-a-s-h).
  const label = 'stash';
  const hit = matches('sah', label, null, '');
  assert.ok(hit);
  assert.equal(hit.kind, 'subsequence');
  assert.equal(hit.rank, MATCH_RANK.subsequence, 'scattered hits rank below everything else');
  assertHonestRanges(hit.ranges, label, 'sah');
  // Out-of-order needles are rejected, not matched "close enough".
  assert.equal(matches('has', label, null, ''), null, 'h-a-s is not a subsequence of s-t-a-s-h');
  assert.equal(matches('hats', label, null, ''), null);
});

test('pinyin initials: zh labels match Latin initials of the whole label (2.9.3 拼音首字母)', () => {
  // Probe evidence: initialsOf('克隆仓库') === 'klck'; cachedInitials feeds the matcher.
  assert.equal(initialsOf('克隆仓库'), 'klck');
  const label = '克隆仓库';
  const full = matches('klck', label, cachedInitials(label), 'clone');
  assert.ok(full);
  assert.equal(full.kind, 'initials');
  assert.equal(full.rank, MATCH_RANK.initials);
  assert.deepEqual(full.ranges, [], 'an initials hit is empty — the match lives in the initials string; highlighting label text for it would be a lie');
  // A subsequence of the initials also hits.
  const partial = matches('kc', label, cachedInitials(label), 'clone');
  assert.ok(partial);
  assert.equal(partial.kind, 'initials');
});

test('initials beat a ragged letter-subsequence (zh users typing kc mean 克隆…, not any label containing k…c)', () => {
  // Probe evidence: initialsOf('克隆 keep coding') === 'klkeepcoding', so 'kc' both
  // subsequences the label text (k…c) and matches the initials (k@0…c@6) — initials must win.
  const label = '克隆 keep coding';
  assert.equal(initialsOf(label), 'klkeepcoding');
  const hit = matches('kc', label, cachedInitials(label), '');
  assert.ok(hit);
  assert.equal(hit.kind, 'initials');
  assert.deepEqual(hit.ranges, []);
});

test('initials pass needs an initials string; Latin labels have none (initialsOf is null without pinyin)', () => {
  // Probe evidence: initialsOf('commit changes') === null — the zh pass cannot hijack Latin labels.
  assert.equal(initialsOf('commit changes'), null);
  assert.equal(matches('klck', 'Clone repository', cachedInitials('Clone repository'), 'clone'), null, 'no pinyin and no literal route means no match');
  const scattered = matches('cts', 'commit changes', cachedInitials('commit changes'), 'commit.stash');
  assert.ok(scattered);
  assert.equal(scattered.kind, 'subsequence', 'without an initials string the scattered route still ranks as subsequence');
  assertHonestRanges(scattered.ranges, 'commit changes', 'cts');
  assert.equal(matches('klck', '克隆仓库', null, ''), null, 'no initials passed = no initials hit, even for a zh label');
});

test('malformed but explainable: needle longer than every candidate never matches', () => {
  assert.equal(matches('abcdef', 'stash', null, 'stash'), null);
  assert.equal(matches('stashez', 'stash', null, 'stash'), null);
});

test('CJK needles hit the prefix route too (matching works on raw codepoints, lowercasing is a no-op)', () => {
  const label = '新建 branch';
  const hit = matches('新', label, cachedInitials(label), 'new.branch');
  assert.ok(hit);
  assert.equal(hit.kind, 'prefix');
  assert.equal(hit.fromLabel, true);
  assert.equal(label.slice(hit.ranges[0].start, hit.ranges[0].end), '新');
});

test('fromLabel invariant holds across every kind the matcher can return (ranges belong to the named candidate)', () => {
  // The docstring promises: fromLabel=true ⇔ ranges index into label. Id-prefix hits
  // alone are fromLabel=false. Any range-carrying, fromLabel=true hit must slice label==needle.
  const probes: Array<[string, string, string]> = [
    ['revert', 'revert last commit', 'revert-commit'],
    ['commit', 'revert last commit', ''],
    ['ommit', 'revert last commit', ''],
    ['sah', 'stash', ''],
    ['branch', '新建 branch', 'new.branch'],
    ['仓库', '克隆仓库', 'clone'],
  ];
  for (const [needle, label, id] of probes) {
    const hit = matches(needle, label, cachedInitials(label), id);
    assert.ok(hit, `${needle} should hit ${label}`);
    if (hit.fromLabel) {
      assertHonestRanges(hit.ranges, label, needle);
    } else {
      assertHonestRanges(hit.ranges, id.toLowerCase(), needle);
    }
  }
});
