/**
 * CSS-citation hygiene for the diff stylesheets this lane owns.
 *
 * The house convention is that a hard-coded value is justified by naming the
 * rule it mirrors ("16px icon = `.ag-conflict-icon` font-size"). Some cites
 * also carried a hard line number into app.css or a sibling stylesheet.
 * app.css is over 4900 lines and every lane edits it, so those numbers rot —
 * and a wrong line number is worse than none, because the next reader trusts
 * it and opens the wrong rule. This has bitten three times; hunk-check-layout.test.ts
 * now pins app.css and diff-hover.css, and this test pins the remaining four
 * diff files.
 *
 * It fails when:
 *  - a comment in DiffArea.tsx, diff-conflict.css, diff-image.css or
 *    diff-threeway.css contains a `something.css:1234` line citation —
 *    cite the rule name instead, it cannot drift;
 *  - only comment text is checked: CSS has block comments only (`//` is not
 *    a CSS comment — same stripper as scripts/check-styles.mjs), while the
 *    TSX file carries both `//` and `/* *\/` forms, so both are stripped
 *    there, with the same whitespace-guard that keeps `https://` alive.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

/** Block comments only — `//` is not a comment in CSS and `url(//host/x)` is real. */
const stripCssComments = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, '');

/** Both forms, for TS/TSX; the `(^|[\s;{])` guard keeps `https://` alive (check-styles.mjs). */
const stripTsComments = (text: string) =>
  stripCssComments(text).replace(/(^|[\s;{])\/\/[^\n]*/g, '$1');

const OWNED: ReadonlyArray<readonly [name: string, rel: string, strip: (t: string) => string]> = [
  ['DiffArea.tsx', '../../components/diff/DiffArea.tsx', stripTsComments],
  ['diff-conflict.css', '../diff-conflict.css', stripCssComments],
  ['diff-image.css', '../diff-image.css', stripCssComments],
  ['diff-threeway.css', '../diff-threeway.css', stripCssComments],
];

test('no comment in the owned diff files cites a hard stylesheet line number', () => {
  for (const [name, rel, strip] of OWNED) {
    const file = path.resolve(import.meta.dirname, rel);
    const text = strip(fs.readFileSync(file, 'utf8'));
    const hits = [...text.matchAll(/\b[\w-]+\.css:\d+/g)].map((m) => m[0]);
    assert.equal(
      hits.length,
      0,
      `${name} cites line numbers (${hits.join(', ')}) in a comment — line numbers rot when ` +
        'lines are inserted above them and mislead the next reader; name the rule instead',
    );
  }
});
