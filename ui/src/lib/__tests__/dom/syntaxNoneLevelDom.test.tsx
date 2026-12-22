/**
 * DOM behaviour suite: syntax coloring survives highlight level "none" (DESIGN.md D237).
 *
 * Regression pin for the "语法高亮没生效" report: the ai_terminal override set
 * diff.highlight = "none", and the first cut of D234 read that as "no decoration at
 * all, syntax included" — a switch the user never touched silently dimmed the colors
 * their syntaxHighlighting switch turned on. What fails if this suite is deleted:
 * 1. level "none" swallowing syntax spans again — the exact bug, on the exact
 *    component (LineContent) that produced it;
 * 2. "none" without syntax regressing into stray marks — no tokens still means the
 *    bare text path, nothing else changed;
 * 3. word marks losing their dominance in the nesting at word levels — the colored
 *    run must sit INSIDE the <mark>, never the other way around;
 * 4. the lines level losing its ag-line-highlight wash once syntax wraps the body.
 */
import * as fx from '../../../__tests__/domFixture';
import test from 'node:test';
import assert from 'node:assert/strict';

import type { SyntaxTokenSpan } from '../../syntaxHighlight';

type LineContentModule = typeof import('../../../components/diff/LineContent');

type Props = Parameters<LineContentModule['LineContent']>[0];

async function setup() {
  const [fxApp, lineContent] = await Promise.all([
    fx.app(),
    import('../../../components/diff/LineContent'),
  ]);
  return { fxApp, lineContent };
}

/** The word "const" colored as a keyword, rest plain, tiling the whole line. */
const KEYWORD_TOKENS: SyntaxTokenSpan[] = [
  { start: 0, end: 5, cls: 'ag-syn-keyword' },
  { start: 5, end: 20, cls: null },
];

function baseProps(over: Partial<Props>): Props {
  return {
    text: 'const x = value + 1;',
    other: null,
    level: 'none',
    showWhitespace: false,
    changed: false,
    side: 'right',
    ...over,
  };
}

test('level none keeps syntax colors (D237)', async () => {
  const { lineContent } = await setup();
  const mounted = await fx.mountUi(
    // React.createElement through the module namespace keeps the fixture rule
    // that app code is only touched after jsdom exists.
    (await import('react')).createElement(lineContent.LineContent, baseProps({
      changed: true,
      syntax: KEYWORD_TOKENS,
    })),
  );
  try {
    const colored = mounted.container.querySelectorAll('span.ag-syn-keyword');
    assert.equal(colored.length, 1, 'keyword span must survive level none');
    assert.equal(colored[0]!.textContent, 'const');
    assert.equal(mounted.container.querySelectorAll('mark').length, 0,
      'level none must still not paint word marks');
    assert.equal(mounted.container.textContent, 'const x = value + 1;');
  } finally {
    mounted.unmount();
  }
});

test('level none without syntax stays bare text', async () => {
  const { lineContent } = await setup();
  const mounted = await fx.mountUi(
    (await import('react')).createElement(lineContent.LineContent, baseProps({
      changed: true,
      syntax: null,
    })),
  );
  try {
    assert.equal(mounted.container.querySelector('span'), null);
    assert.equal(mounted.container.querySelector('mark'), null);
    assert.equal(mounted.container.textContent, 'const x = value + 1;');
  } finally {
    mounted.unmount();
  }
});

test('word marks keep the outer nesting at word level', async () => {
  const { lineContent } = await setup();
  const mounted = await fx.mountUi(
    (await import('react')).createElement(lineContent.LineContent, baseProps({
      level: 'words',
      other: 'let x = value + 1;',
      changed: true,
      syntax: [{ start: 0, end: 5, cls: 'ag-syn-keyword' }],
    })),
  );
  try {
    const marks = mounted.container.querySelectorAll('mark.ag-word-mark');
    assert.ok(marks.length >= 1, 'word level still marks the change');
    const colored = mounted.container.querySelector('span.ag-syn-keyword');
    assert.ok(colored, 'keyword span still present');
    // The colored run decorates inside the mark, never around it.
    assert.ok(marks[0]!.contains(colored!), 'color nests inside the mark');
  } finally {
    mounted.unmount();
  }
});

test('lines level keeps its wash around syntax body', async () => {
  const { lineContent } = await setup();
  const mounted = await fx.mountUi(
    (await import('react')).createElement(lineContent.LineContent, baseProps({
      level: 'lines',
      other: 'let x = value + 1;',
      changed: true,
      syntax: [{ start: 0, end: 5, cls: 'ag-syn-keyword' }],
    })),
  );
  try {
    const wash = mounted.container.querySelector('span.ag-line-highlight');
    assert.ok(wash, 'lines level still paints its wash');
    assert.ok(wash!.querySelector('span.ag-syn-keyword'), 'colors nest inside the wash');
  } finally {
    mounted.unmount();
  }
});
