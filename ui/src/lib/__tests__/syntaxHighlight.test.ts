// Syntax highlighting unit tests (DESIGN.md D234). The engine load is the
// real lazy import; everything below it is deterministic.
import test from 'node:test';
import assert from 'node:assert/strict';
import { detectLanguage } from '../syntaxLanguages';
import {
  buildFileSyntax,
  ensureSyntaxEngine,
  mergeTokenRuns,
  syntaxEngineReady,
} from '../syntaxHighlight';
import type { FileDiffHunkDto } from '../../api/types';

test('detectLanguage maps basenames, extensions and shebangs', () => {
  assert.equal(detectLanguage('src/main.c'), 'c');
  assert.equal(detectLanguage('app.min.js'), null);
  assert.equal(detectLanguage('theme.min.css'), null);
  assert.equal(detectLanguage('.env.local'), 'properties');
  assert.equal(detectLanguage('Dockerfile'), 'dockerfile');
  assert.equal(detectLanguage('build.gradle'), 'gradle');
  assert.equal(detectLanguage('build.gradle.kts'), 'kotlin');
  assert.equal(detectLanguage('notes.unknownext'), null);
  assert.equal(detectLanguage('script'), null, 'extensionless names carry no language by themselves');
});

test('detectLanguage reads a shebang when the name says nothing', () => {
  assert.equal(detectLanguage('scripts/deploy', '#!/usr/bin/env python3'), 'python');
  assert.equal(detectLanguage('scripts/deploy', '#!/bin/sh'), 'bash');
});

function hunk(lines: FileDiffHunkDto['lines']): FileDiffHunkDto {
  return { leftStart: 1, leftCount: 0, rightStart: 1, rightCount: 0, lines };
}

test('buildFileSyntax returns null without an engine, hunks, or a language', async () => {
  assert.equal(buildFileSyntax('main.c', []), null);
  await ensureSyntaxEngine();
  assert.equal(syntaxEngineReady(), true);
  assert.equal(buildFileSyntax('app.min.js', [hunk([{ status: 'context', text: 'x', leftLine: 1, rightLine: 1 }])]), null);
  assert.equal(buildFileSyntax('notes.unknownext', [hunk([{ status: 'context', text: 'x', leftLine: 1, rightLine: 1 }])]), null);
});

test('a block comment spanning hunk lines decorates both lines', async () => {
  await ensureSyntaxEngine();
  const file = buildFileSyntax(
    'widget.c',
    [
      hunk([
        { status: 'context', text: '/* opening comment', leftLine: 11, rightLine: 11 },
        { status: 'context', text: '   still open */', leftLine: 12, rightLine: 12 },
        { status: 'context', text: 'int main(void) { return 0; }', leftLine: 13, rightLine: 13 },
      ]),
    ],
  );
  assert.ok(file);
  assert.equal(file.lang, 'c');
  const t12 = file.tokens('right', 12);
  assert.ok(t12 && t12.length > 0, 'line 12 keeps the comment token from the block parse');
  assert.ok(t12!.every((span) => span.cls === 'ag-syn-comment'));
  const t13 = file.tokens('right', 13);
  assert.ok(t13!.some((span) => span.cls === 'ag-syn-keyword'), 'int is a keyword on the next line');
  assert.equal(file.tokens('right', 999), null, 'a line outside the hunk has no tokens');
  assert.equal(file.tokens('right', null), null);
});

test('an added line has tokens only on the right side', async () => {
  await ensureSyntaxEngine();
  const file = buildFileSyntax('tool.py', [
    hunk([{ status: 'added', text: 'import os', leftLine: null, rightLine: 7 }]),
  ]);
  assert.ok(file);
  assert.ok(file.tokens('right', 7)!.some((span) => span.cls === 'ag-syn-keyword'));
  assert.equal(file.tokens('left', 7), null);
});

test('mergeTokenRuns keeps characters and marks; tokens only decorate', () => {
  const segments = [
    { text: 'int ', changed: false },
    { text: 'x', changed: true },
    { text: ' = 1;', changed: false },
  ];
  const tokens = [
    { start: 0, end: 3, cls: 'ag-syn-keyword' },
    { start: 4, end: 5, cls: 'ag-syn-variable' },
    { start: 6, end: 9, cls: null },
  ];
  const runs = mergeTokenRuns(segments, tokens);
  assert.equal(runs.map((r) => r.text).join(''), 'int x = 1;');
  assert.deepEqual(runs, [
    { text: 'int', changed: false, cls: 'ag-syn-keyword' },
    { text: ' ', changed: false, cls: null },
    { text: 'x', changed: true, cls: 'ag-syn-variable' },
    { text: ' = 1;', changed: false, cls: null },
  ]);
});

test('mergeTokenRuns passes segments through untouched when tokens are absent', () => {
  const segments = [
    { text: 'a', changed: true },
    { text: 'b', changed: false },
  ];
  assert.deepEqual(mergeTokenRuns(segments, null), [
    { text: 'a', changed: true, cls: null },
    { text: 'b', changed: false, cls: null },
  ]);
});

test('mergeTokenRuns truncates a token that runs past the line', () => {
  // A block-parse line shorter than the token span (defensive: tokens come
  // from a tiling of the same text, but a mismatch must not invent text).
  const runs = mergeTokenRuns([{ text: 'ab', changed: false }], [
    { start: 0, end: 99, cls: 'ag-syn-string' },
  ]);
  assert.equal(runs.map((r) => r.text).join(''), 'ab');
  assert.ok(runs.every((r) => r.cls === 'ag-syn-string'));
});
