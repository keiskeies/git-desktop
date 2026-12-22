/**
 * Contract guards for the compare-with-local dialog (DESIGN.md 2.14.2
 * 「提交右键 → Compare with Local」), UI half. Three layers, in the order each
 * failure would reach a user:
 *
 * A) `localSideCopy` — the engine's naming trio (`unbornHead`/`detached`/
 *    `branch`) becomes one phrase through exactly one decision point, so it is
 *    unit-tested directly. The dialog needs a DOM this harness does not have;
 *    the helper is pure and imports fine.
 *
 * B) Dual-locale catalog resolution. check-i18n.mjs proves LITERAL `t('…')`
 *    keys exist; the local-side sentence is composed from a COMPUTED key
 *    (`t(side.key, side.options)`), which the scanner cannot see, so only
 *    runtime resolution against both catalogs proves key/param agreement
 *    (D83⑥ — the posture of commitTemplate.test.ts).
 *
 * C) Source assertions pin the wiring a render would show — arm-gated toolbar,
 *    single-column body, the re-aimed `openWorktreeDiff` call, the ungated
 *    menu row — the list-nav-wiring.test.ts way: no DOM exists here, so the
 *    render path can only be pinned as source.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
// @ts-ignore -- no @types/node; node:module's registerHooks exists at runtime, and
// extending node-test-shim.d.ts belongs to another lane's file ownership.
import hooks from 'node:module';
import { availableLanguages, changeLanguage, i18n } from '../i18n/index';
import type { CompareLocalDto } from '../api/types';

type HooksBag = {
  registerHooks(hooks: {
    load(url: string, context: unknown, nextLoad: (url: string, context: unknown) => unknown): unknown;
  }): void;
};

// CompareDialog.tsx owns its stylesheet (styles/compare-local.css, imported by
// the component itself), and Node cannot load `.css` at all — stub the import
// so the module under test loads. Stylesheets are not under test here;
// list-nav-wiring pins their contract as text the same way.
(hooks as HooksBag).registerHooks({
  load(url, context, nextLoad) {
    if (typeof url === 'string' && /\.css(?=($|\?))/.test(url)) {
      return { format: 'module', source: 'export default ""', shortCircuit: true };
    }
    return nextLoad(url, context);
  },
});

// The dialog module loads through the stock loader's `tsx` compilation; the
// Tauri boundary is safe at import time (it only fails on invoke, and nothing
// here invokes).
const { localSideCopy } = await import('../components/log/CompareDialog');

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');
const dialogSrc = read('components', 'log', 'CompareDialog.tsx');
const paneSrc = read('components', 'log', 'CommitListPane.tsx');

const t = (key: string, options?: Record<string, unknown>) => String(i18n.t(key, options));

/** A resolved sentence: not a fallen-through key, no survived placeholder. */
const assertResolves = (text: string) => {
  assert.ok(text.length > 0, 'resolved copy must not be empty');
  assert.ok(!text.startsWith('compare.'), `key fell through unresolved: ${text}`);
  assert.ok(!/\{\{|\}\}/.test(text), `interpolation placeholder survived: ${text}`);
};

/** A DTO with every contract field present; each test overrides the trio. */
const dto = (over: Partial<CompareLocalDto>): CompareLocalDto => ({
  commit: 'a'.repeat(40),
  commitSubject: 'subject under test',
  detached: false,
  branch: 'main',
  unbornHead: false,
  files: [],
  ...over,
});

const phrase = (side: { key: string; options?: Record<string, unknown> }) => t(side.key, side.options);

for (const language of availableLanguages) {
  test(`compareLocal: the naming trio maps to one sentence per state (${language})`, async () => {
    await changeLanguage(language);
    const unborn = localSideCopy(dto({ unbornHead: true, detached: false, branch: null }));
    const detached = localSideCopy(dto({ unbornHead: false, detached: true, branch: null }));
    const attached = localSideCopy(dto({ unbornHead: false, detached: false, branch: 'feature/x' }));
    assert.equal(unborn.key, 'compare.localSideUnborn');
    assert.equal(detached.key, 'compare.localSideDetached');
    assert.equal(attached.key, 'compare.localSideBranch');
    // The branch name is the only parameter the branch sentence needs, and it
    // flows through verbatim — the sentence must not invent or drop a refname.
    assert.deepEqual(attached.options, { branch: 'feature/x' });
    assert.equal(unborn.options, undefined);

    // The order of the one decision is the contract: an unborn HEAD is neither
    // attached nor detached, so unborn is checked first and a reordering that
    // lets `detached`/`branch` shadow it would mislabel the very state the DTO
    // exists to distinguish (DESIGN.md 4.12). The DTO never sends both flags,
    // but the precedence must not depend on that.
    const contradictory = localSideCopy(dto({ unbornHead: true, detached: true, branch: 'main' }));
    assert.equal(contradictory.key, 'compare.localSideUnborn');

    // And all three resolve — against the real catalog, in this language — to
    // three different sentences (one state, one sentence).
    const texts = [phrase(unborn), phrase(detached), phrase(attached)];
    texts.forEach(assertResolves);
    assert.equal(new Set(texts).size, 3, 'each HEAD state needs its own sentence');
    assert.ok(phrase(attached).includes('feature/x'));
  });

  test(`compareLocal: every dialog key resolves with its parameters (${language})`, async () => {
    await changeLanguage(language);
    for (const key of ['compare.menuCommitLocal', 'compare.emptyFilesLocal', 'compare.loadingLocal']) {
      assertResolves(t(key));
    }
    // The composed title: the exact params the dialog passes (subject, short
    // hash, resolved local phrase) must all land, or the title silently drops
    // the half that names the comparison.
    const local = t('compare.localSideDetached');
    const title = t('compare.titleLocal', { commit: 'Subject under test', hash: 'abc1234', local });
    assertResolves(title);
    assert.ok(title.includes('Subject under test'));
    assert.ok(title.includes('abc1234'));
    assert.ok(title.includes(local));
    // An unreadable subject is contractually possible (the engine reads metadata
    // best-effort); the title must survive it rather than fall back to a key.
    assertResolves(t('compare.titleLocal', { commit: '', hash: 'abc1234', local }));
  });
}

test('compareLocal: the dialog renders one checkout arm, not a second branch arm', () => {
  // Own arm of the dialog union, own read.
  assert.match(dialogSrc, /const localOpen = dialog\?\.kind === 'compareLocal'/);
  assert.match(dialogSrc, /type: 'compareLocal', repoId, rev/);
  // No toolbar on the local arm: one fixed comparison has no dot-mode to toggle
  // and no merge base to name, and an empty strip is chrome with nothing in it.
  assert.match(dialogSrc, /\{!localOpen \? \(\s*<div className="ag-compare-toolbar">/);
  // One-column body only on the local arm (the class pairs with the compound
  // override in styles/compare-local.css), and the commit column is conditional.
  assert.match(dialogSrc, /localOpen \? 'ag-compare-body ag-compare-body-single' : 'ag-compare-body'/);
  assert.match(dialogSrc, /\{filesColumn\}\s*\{localOpen \? null : \(/);
  // Two empties, two truths: "nothing between two revisions" vs "the checkout
  // matches this commit exactly" are different findings and must not share a line.
  assert.match(dialogSrc, /localOpen \? t\('compare\.emptyFilesLocal'\) : t\('compare\.emptyFiles'\)/);
  // The title arrives with the answer — named from the resolved DTO, not from
  // the requested abbreviation, and a failure reuses the shared failed sentence.
  assert.match(dialogSrc, /localTitle = t\('compare\.failed'\)/);
  assert.match(dialogSrc, /localTitle = t\('compare\.titleLocal'/);
  assert.match(dialogSrc, /localSideCopy\(localData\)/);
  // Per-file open: a worktree tab re-aimed at the engine's resolved commit —
  // NOT `openCommitDiff`, which shows commit↔parent while every row of this
  // dialog promises commit↔working tree.
  assert.match(dialogSrc, /if \(localOpen && localData\) \{/);
  assert.match(
    dialogSrc,
    /openWorktreeDiff\(repoId, file\.path, \{\s*baseline: \{ type: 'revspec', spec: localData\.commit \},\s*\}\);/,
  );
  // Enter on a local row is always available: the DTO the rows came from already
  // carries the anchor; only the branch arm depends on a loaded commit.
  assert.match(dialogSrc, /canActivate: \(\) => \(localOpen \? true : commits\.length > 0\)/);
});

test('compareLocal: the single-column override wins on specificity, not order', () => {
  const css = read('styles', 'compare-local.css');
  // The app-level grid is the shared two-track one (app.css owns it); the local
  // arm collapses it to one track via a TWO-class selector, because a bundler's
  // module graph does not guarantee import order — specificity does.
  assert.match(css, /\.ag-compare-body\.ag-compare-body-single \{/);
  assert.match(css, /grid-template-columns: minmax\(0, 1fr\);/);
});

test('compareLocal: the commit-menu row is read-only and ungated', () => {
  assert.match(paneSrc, /id: 'compare-checkout'/);
  assert.match(paneSrc, /label: t\('compare\.menuCommitLocal'\)/);
  assert.match(paneSrc, /openDialog\(\{ kind: 'compareLocal', rev: commit\.id \}\)/);
  // Placement: directly after the plain diff row and before the branch-compare
  // submenu — the compare cluster stays together.
  assert.match(paneSrc, /id: 'show-diff'[\s\S]*id: 'compare-checkout'[\s\S]*id: 'compare-branch'/);
  // Ungated by construction: the row carries neither `disabled` nor `hint`,
  // because a read-only viewer is never blocked by opsBlocked or branch
  // protection (those guard writes; disabling a viewer teaches the menu lies).
  const row = paneSrc.slice(paneSrc.indexOf("id: 'compare-checkout'"), paneSrc.indexOf('...(compareBranches'));
  assert.ok(row.length > 0);
  assert.equal(/disabled|hint|opsBlocked|protected/i.test(row), false);
});
