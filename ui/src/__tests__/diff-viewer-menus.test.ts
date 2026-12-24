/**
 * Contract guards for DESIGN.md 2.12.5 「Diff 查看器」 — the four right-click
 * targets (标签页 / 头部 hash·path / 行·选中文本 / 空白区).
 *
 * Two layers on purpose:
 *
 * A) The PURE builders in components/diff/diffMenus.ts are pinned as entry
 *    tables (2.12.9 菜单快照). These two menus exist precisely because the
 *    pointer addresses nothing, so every interesting decision is structural:
 *    which rows are honest-disabled, with which reason (D32/D52③ — a disabled
 *    row must state the truth, hiding is not an option).
 *
 * B) The three menu surfaces DiffArea itself builds (tab strip, header bar,
 *    delegated row entry) are pinned as SOURCE assertions, the
 *    statusbar-menus.test.ts way: no DOM exists in this harness and a render
 *    of DiffArea would import Tauri-bound modules for nothing.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { transformSync } from 'esbuild';
// @ts-ignore -- no @types/node; node:module's registerHooks exists at runtime, and
// extending node-test-shim.d.ts belongs to another lane's file ownership.
import hooks from 'node:module';

import { stageScope } from '../lib/stageScope';
import type { DiffSettings } from '../api/types';
import { defaultSettings } from '../api/types';
import type { MenuEntry, MenuItemEntry } from '../components/common/ContextMenu';

// diffMenus imports ContextMenu.tsx (values `item`/`separator`), and
// scripts/test-loader.mjs compiles .ts* with esbuild `loader: 'ts'`, which
// chokes on JSX. Node chains hooks in reverse registration order, so this file
// registers a `.tsx`-capable load hook first and only THEN dynamic-imports the
// builders (same precedent as editMenu.test.ts; fixing the stock loader is out
// of this lane — scripts/ is read-only).
type HooksBag = {
  registerHooks(hooks: {
    load(url: string, context: unknown, nextLoad: (url: string, context: unknown) => unknown): unknown;
  }): void;
};

interface TransformResult {
  code: string;
}

const TSX_ONLY = /\.tsx(?=($|\?))/;
(hooks as HooksBag).registerHooks({
  load(url, context, nextLoad) {
    if (typeof url === 'string' && url.startsWith('file:') && TSX_ONLY.test(url)) {
      const parsed = new URL(url);
      // Windows: pathname is "/D:/x/y" — strip the leading slash, keep the drive.
      const file = decodeURIComponent(parsed.pathname).replace(/^\/([A-Za-z]:)/, '$1');
      const { code } = transformSync(fs.readFileSync(file, 'utf8'), {
        loader: 'tsx',
        format: 'esm',
        jsx: 'automatic',
        sourcefile: file,
      }) as TransformResult;
      return { format: 'module', source: code, shortCircuit: true };
    }
    return nextLoad(url, context);
  },
});

const { blankAreaMenu, editFileItem, fileMenuEntries, threeWayItem, HIGHLIGHT_OPTIONS } = (await import('../components/diff/diffMenus')) as typeof import('../components/diff/diffMenus');

const src = path.resolve(import.meta.dirname, '..');
const diffArea = fs.readFileSync(path.resolve(src, 'components', 'diff', 'DiffArea.tsx'), 'utf8');

/** Identity translator: the tests pin WHICH key a hint carries, not its prose. */
const t = (key: string): string => key;

const fullSettings: DiffSettings = {
  viewMode: 'unified',
  whitespace: 'do_not_ignore',
  highlight: 'words',
  contextLines: 3,
  showWhitespaces: false,
  showLineNumbers: true,
  showIndentGuides: true,
  softWrap: true,
  alignChanges: true,
  showBreadcrumbs: true,
  collapseUnchanged: false,
  syntaxHighlighting: true,
};

const itemsOf = (entries: MenuEntry[]): MenuItemEntry[] =>
  entries.filter((entry): entry is MenuItemEntry => entry.type === 'item');
const byId = (entries: MenuEntry[], id: string): MenuItemEntry => {
  const found = itemsOf(entries).find((entry) => entry.id === id);
  assert.ok(found, `menu has no item '${id}'`);
  return found;
};

test('soft wrap ships on in the fresh settings document (Q4)', () => {
  // defaultSettings() is what a fresh UI document carries before the engine
  // answers; it must agree with `DiffSettings::default` (settings.rs), which
  // also ships softWrap on. The menu still toggles it either way: the checked
  // state comes from live settings (see the blank-area test below), so an
  // explicit stored false is shown unchecked and flips back to true.
  const defaults = defaultSettings();
  assert.equal(defaults.diff.softWrap, true);
  const patches: Partial<DiffSettings>[] = [];
  const entries = blankAreaMenu({ translate: t, settings: defaults.diff, patch: (patch) => patches.push(patch) });
  const row = byId(entries, 'soft-wrap');
  assert.equal(row.checked, true);
  row.onSelect?.();
  assert.deepEqual(patches.at(-1), { softWrap: false });
});

test('blank-area menu carries the 2.12.5 空白区 rows and writes through the patch lane', () => {
  const patches: Partial<DiffSettings>[] = [];
  const entries = blankAreaMenu({ translate: t, settings: fullSettings, patch: (patch) => patches.push(patch) });
  // Every toggle of the DESIGN row is present, checked from live settings.
  assert.equal(byId(entries, 'soft-wrap').checked, fullSettings.softWrap);
  assert.equal(byId(entries, 'show-whitespaces').checked, fullSettings.showWhitespaces);
  assert.equal(byId(entries, 'show-lines').checked, fullSettings.showLineNumbers);
  assert.equal(byId(entries, 'indent-guides').checked, fullSettings.showIndentGuides);
  assert.equal(byId(entries, 'align').checked, fullSettings.alignChanges);
  // The Highlighting Level flyout offers every engine level, one checked.
  const flyout = byId(entries, 'highlight-level').children ?? [];
  assert.deepEqual(
    itemsOf(flyout).map((entry) => entry.id),
    HIGHLIGHT_OPTIONS.map(({ value }) => `highlight-${value}`),
  );
  assert.deepEqual(itemsOf(flyout).filter((entry) => entry.checked).map((entry) => entry.id), ['highlight-words']);
  itemsOf(flyout)[0]?.onSelect?.();
  assert.deepEqual(patches.at(-1), { highlight: 'lines' });
  // Toggles flip their own flag through the SAME lane the settings dialog uses.
  byId(entries, 'soft-wrap').onSelect?.();
  assert.deepEqual(patches.at(-1), { softWrap: false });
  // The detach row is supplied by the surface, not invented here (diffMenus.ts): a
  // caller that omits it renders NO row — and no dangling divider either — because the
  // availability answer lives in `lib/diffDetach`, which this module must not import.
  assert.equal(
    itemsOf(entries).some((entry) => entry.id === 'separate'),
    false,
    'blank-area menu without a detach state renders no detach row',
  );
  assert.equal(entries.at(-1)?.type, 'item', 'the last entry is a row, not a divider');
  // Breadcrumbs is no longer a gap — `DiffSettings.showBreadcrumbs` exists, so the
  // row is a live toggle like the others, checked from settings and flipped through
  // the same patch lane (DESIGN.md 2.5; the D75 blocker was the missing slot).
  const crumbRow = byId(entries, 'breadcrumbs');
  assert.equal(crumbRow.disabled, undefined, 'breadcrumbs is no longer disabled');
  assert.equal(crumbRow.checked, fullSettings.showBreadcrumbs);
  crumbRow.onSelect?.();
  assert.deepEqual(patches.at(-1), { showBreadcrumbs: false });
});

test('the detach row renders whatever lib/diffDetach decides, on every surface', () => {
  const calls: string[] = [];
  const detach = { enabled: true, onDetach: () => calls.push('detach') };
  const entries = blankAreaMenu({
    translate: t,
    settings: fullSettings,
    patch: () => undefined,
    detach,
  });
  const row = byId(entries, 'separate');
  assert.equal(row.label, 'diff.separateWindow');
  assert.equal(row.disabled, false);
  assert.equal(row.hint, undefined, 'a live row promises nothing extra');
  row.onSelect?.();
  assert.deepEqual(calls, ['detach']);
  // A suppressed row keeps its place and states the reason (D52③ honest-disabled),
  // and carries nothing to run — a host that forgets the disabled guard then cannot
  // fire it either.
  const blocked = byId(
    blankAreaMenu({
      translate: t,
      settings: fullSettings,
      patch: () => undefined,
      detach: { enabled: false, blockedReason: 'app.tauriOnlyAction', onDetach: () => calls.push('never') },
    }),
    'separate',
  );
  assert.equal(blocked.disabled, true);
  assert.equal(blocked.hint, 'app.tauriOnlyAction');
  assert.equal(blocked.onSelect, undefined);
  // The divider belongs to the row: with the row present the menu ends ON the row, so
  // "hosts that omit `detach`" and "hosts that render a dangling divider" stay
  // distinguishable — the splice comment in `blankAreaMenu` promises they are.
  const lastRow = entries.at(-1);
  assert.equal(lastRow?.type, 'item', 'the menu cannot end on the detach row divider');
  assert.equal(lastRow?.type === 'item' ? lastRow.id : undefined, 'separate');
});

test('file menu disables the line rows with a reason and keeps the file rows live', () => {
  const calls: string[] = [];
  const entries = fileMenuEntries({
    translate: t,
    scope: stageScope('worktree'),
    absent: false,
    untracked: false,
    onCopyPath: () => calls.push('copy-path'),
    onReveal: () => calls.push('reveal'),
    onOpenEditor: () => calls.push('editor'),
    onHistory: () => calls.push('history'),
    onAddToGitignore: () => calls.push('gitignore'),
    onThreeWay: () => calls.push('three-way'),
  });
  for (const id of ['line-copy', 'line-copy-ln', 'line-select-all', 'line-include', 'line-stage', 'line-split']) {
    const entry = byId(entries, id);
    assert.equal(entry.disabled, true, `${id} must be disabled on a non-text tab`);
    assert.equal(entry.hint, 'diff.noTextLines');
    assert.equal(entry.onSelect, undefined);
  }
  // Revert Hunk keeps the ENGINE's refusal, which outranks "no text lines": on a
  // worktree tab the scope answers nothing, so the content type is the whole story
  // (`RevertRefusal::NonText`, the same sentence a real dispatch would answer with).
  assert.equal(byId(entries, 'line-revert-hunk').hint, 'revert.binary');
  assert.equal(byId(entries, 'line-revert-hunk').disabled, true);
  // The stage-direction labels on a worktree tab, pinned next to the staged ones
  // below so the pair is read as one rule: the label follows the scope direction.
  assert.equal(byId(entries, 'line-split').label, 'context.splitChunks');
  assert.equal(byId(entries, 'line-stage').label, 'diff.stageLines');
  // File-level rows act on the PATH and stay live (brief: image tabs keep them).
  // `editor` carries `disabled: absent` (false here) — falsy is "live", the
  // assertion pins behaviour, not key presence.
  for (const id of ['copy-path', 'reveal', 'editor', 'history']) {
    assert.equal(Boolean(byId(entries, id).disabled), false, `${id} must stay live on a non-text tab`);
    byId(entries, id).onSelect?.();
  }
  assert.deepEqual(calls, ['copy-path', 'reveal', 'editor', 'history']);
  // The 3-way row survives the non-text short-circuit (diffMenus.ts): availability
  // is the SCOPE's answer, and the dialog reports an un-partitionable shape with
  // the engine's own sentence — a menu-side "no text lines" would be a weaker,
  // second opinion that can disagree with the dialog.
  assert.equal(byId(entries, 'three-way').disabled, false);
  assert.equal(byId(entries, 'three-way').hint, undefined);
  byId(entries, 'three-way').onSelect?.();
  assert.equal(calls.at(-1), 'three-way');
  // Include row follows the capability table (2.9.1), and the table now answers
  // `includable: true` for the staged scope too: `unstageHunks` consumes the
  // exclusions, so the column and its menu switch are that write's operand rather
  // than invisible state. Pinning presence per scope is what catches the day an arm
  // changes without the write changing with it.
  const staged = fileMenuEntries({
    translate: t,
    scope: stageScope('staged'),
    absent: false,
    untracked: false,
    onCopyPath: () => undefined,
    onReveal: () => undefined,
    onOpenEditor: () => undefined,
    onHistory: () => undefined,
    onAddToGitignore: () => undefined,
    onThreeWay: () => undefined,
  });
  assert.equal(byId(staged, 'line-include').disabled, true, 'a non-text tab still cannot toggle it');
  // The unstage direction must be named by the rows that write lines: a staged tab
  // told it can 「拆分变更块并暂存所选行」 promises the one write it cannot perform.
  assert.equal(byId(staged, 'line-split').label, 'context.unstageSplitChunks');
  assert.equal(byId(staged, 'line-stage').label, 'context.lineMenuUnstageLines');
  // The staged tab keeps the 3-way entry (lib/stageScope.ts): its own content is
  // the editor's left column, so this is the one scope where the editor explains
  // where a line went.
  assert.equal(byId(staged, 'three-way').disabled, false);
  // An absent-side file has nothing for an editor to open (engine resolves the
  // worktree path); untracked worktree files earn the .gitignore row.
  const absentEntries = fileMenuEntries({
    translate: t,
    scope: stageScope('worktree'),
    absent: true,
    untracked: false,
    onCopyPath: () => undefined,
    onReveal: () => undefined,
    onOpenEditor: () => undefined,
    onHistory: () => undefined,
    onAddToGitignore: () => undefined,
    onThreeWay: () => undefined,
  });
  assert.equal(byId(absentEntries, 'editor').disabled, true);
  assert.equal(byId(absentEntries, 'editor').hint, 'diff.openFileMissing');
  const untrackedEntries = fileMenuEntries({
    translate: t,
    scope: stageScope('worktree'),
    absent: false,
    untracked: true,
    onCopyPath: () => undefined,
    onReveal: () => undefined,
    onOpenEditor: () => undefined,
    onHistory: () => undefined,
    onAddToGitignore: () => calls.push('gitignore'),
    onThreeWay: () => undefined,
  });
  byId(untrackedEntries, 'gitignore').onSelect?.();
  assert.equal(calls.at(-1), 'gitignore');
});

test('the non-text revert row quotes the scope exit only when a binary can follow it', () => {
  // The scope arms differ in whether their advice survives a content type with no
  // change blocks (lib/stageScope.revertHunkHintKeyForNonText): a commit tab's exit
  // is File History 「取得此版本」, which restores a whole file and is the same work on a
  // PNG; the staged and off-baseline arms both end in "…and revert this change
  // block", which this target has none of, so the engine's own refusal replaces them.
  const forScope = (scope: ReturnType<typeof stageScope>, absent = false) =>
    byId(
      fileMenuEntries({
        translate: t,
        scope,
        absent,
        untracked: false,
        onCopyPath: () => undefined,
        onReveal: () => undefined,
        onOpenEditor: () => undefined,
        onHistory: () => undefined,
        onAddToGitignore: () => undefined,
        onThreeWay: () => undefined,
      }),
      'line-revert-hunk',
    );

  assert.equal(forScope(stageScope('commit')).hint, 'context.revertHunkHint');
  assert.equal(forScope(stageScope('stash')).hint, 'context.revertHunkHint');
  // Two engine refusals, chosen by the state the pane is TOLD rather than sniffed:
  // `RevertRefusal::WorktreeMissing` for an absent worktree file, `NonText` for
  // binary / oversized / image. Both stay disabled with no onSelect — the menu is
  // describing the refusal, not attempting it.
  const missing = forScope(stageScope('worktree'), true);
  assert.equal(missing.hint, 'revert.worktree_missing');
  assert.equal(missing.disabled, true);
  assert.equal(missing.onSelect, undefined);
  assert.equal(forScope(stageScope('staged')).hint, 'revert.binary');
  assert.equal(forScope(stageScope('worktree', { type: 'index' })).hint, 'revert.binary');
});

test('the 3-way row is gated by scope, and a surface may replace the reason', () => {
  // A commit tab is a historical view: the editor's middle column writes the
  // index, so the row is visible and honest-disabled with the capability sentence
  // (D32/D52③ — the hint names what is missing, it does not hide the row).
  const entries = fileMenuEntries({
    translate: t,
    scope: stageScope('commit'),
    absent: false,
    untracked: false,
    onCopyPath: () => undefined,
    onReveal: () => undefined,
    onOpenEditor: () => undefined,
    onHistory: () => undefined,
    onAddToGitignore: () => undefined,
    onThreeWay: () => {
      throw new Error('a disabled row must not carry a reachable onSelect');
    },
  });
  const row = byId(entries, 'three-way');
  assert.equal(row.disabled, true);
  assert.equal(row.hint, 'diff.threeWayUnsupportedScope');
  assert.equal(row.onSelect, undefined);

  // A worktree tab re-aimed at another baseline is NOT a historical view — its
  // right column IS the working tree — so the generic sentence would be false
  // there, and it would also hide the fix (re-aim the baseline). Read off the
  // scope's `offBaseline` axis rather than a string each call site passes, which is
  // what keeps the tab, line and file menus of one file from disagreeing.
  const offBaseline = fileMenuEntries({
    translate: t,
    scope: stageScope('worktree', { type: 'revspec', spec: 'refs/tags/v1' }),
    absent: false,
    untracked: false,
    onCopyPath: () => undefined,
    onReveal: () => undefined,
    onOpenEditor: () => undefined,
    onHistory: () => undefined,
    onAddToGitignore: () => undefined,
    onThreeWay: () => undefined,
  });
  const offRow = byId(offBaseline, 'three-way');
  assert.equal(offRow.disabled, true);
  assert.equal(offRow.hint, 'diff.threeWayOffBaseline');
  assert.equal(offRow.onSelect, undefined);

  // A surface that knows something the scope table cannot — a conflicted path, a
  // multi-selection — supplies its own reason. The scope sentence is the fallback,
  // never a generic lie pasted over the real one (CommitPanel passes both).
  const blocked = itemsOf([
    threeWayItem({
      translate: t,
      scope: stageScope('worktree'),
      blockedReason: 'context.compareThreeWaySingleOnly',
      onOpen: () => undefined,
    }),
  ])[0]!;
  assert.equal(blocked.disabled, true);
  assert.equal(blocked.hint, 'context.compareThreeWaySingleOnly');
  assert.equal(blocked.onSelect, undefined);
});

test('the context bar menu copies the two values it displays and opens the two history surfaces', () => {
  // 2.12.5 头部 hash/path row, asserted as source: the bar is the menu target
  // and its five rows are exactly Copy Hash / Copy Path / Open in Log /
  // File History / Annotate.
  assert.match(diffArea, /className="ag-diff-context" onContextMenu=\{.*headerMenu\(activeTab\)/);
  assert.match(diffArea, /label: t\('log\.copyHash'\)[\s\S]*?disabled: contextHash === ''/);
  // The FULL anchor id is copied — short hashes are display-only (mirrors the
  // copyBlameHash rule the blame menu already enforces).
  assert.match(diffArea, /onSelect: \(\) => void copyLineText\(contextHash\)/);
  // Open in Log reuses the one handoff StatusBar/TitleBar proved: Log tab +
  // the ag:show-log event; only commit tabs pre-select (worktree/staged/stash
  // anchors are not graph rows).
  assert.match(diffArea, /log\.setTab\('log'\)/);
  assert.match(diffArea, /dispatchEvent\(new CustomEvent\('ag:show-log'\)\)/);
  assert.match(diffArea, /if \(tab\.kind === 'commit' && repoId\) void log\.selectCommit\(repoId, tab\.commitId\)/);
  assert.match(diffArea, /openDialog\(\{ kind: 'fileHistory', path: tab\.path \}\)/);
  // Blame is a CHECKED toggle greyed with the scope reason (2.9.7 blameable).
  // Read through `tabScope(tab)` rather than `stageScope(tab.kind)`: the capability
  // table's own contract is that a caller cannot thread a tab and a baseline from
  // different tabs, so a menu that passed the kind alone could not be trusted to
  // agree with the toolbar about the same tab.
  assert.match(diffArea, /checked: blameOn,[\s\S]*?disabled: !tabScope\(tab\)\.blameable/);
});

test('one delegated handler picks row vs blank vs file menu by what is on screen', () => {
  // 2.12.8 snapshot rule: the menu may only describe what the view shows —
  // non-text status short-circuits to the file menu before any row lookup.
  assert.match(diffArea, /if \(diff\.status !== 'text'\) \{\s*openMenuAt\(x, y, fileMenu\(activeTab\), null\)/);
  // An addressed (pointer or hover-memory) row keeps the line menu; anything
  // else opens the blank-area menu at the cursor.
  assert.match(diffArea, /const entries = lineMenu\(rowIndex, pane\)/);
  assert.match(diffArea, /openMenuAt\(x, y, blankMenu\(\), target\)/);
  // Loading/error states render no content the menu could make claims about.
  assert.match(diffArea, /if \(!activeTab \|\| !diff \|\| loading \|\| error\) return/);
});

test('the edit row on a worktree tab is a live unchecked toggle', () => {
  // DESIGN.md 2.3 row ⑨. A worktree tab's right column IS the working-tree file
  // (lib/stageScope.ts `editable`), so a menu that greyed this row would disagree
  // with the enabled ✎ toolbar button on the same tab — the 4.10 lie the shared
  // factory exists to prevent.
  const onToggle = () => undefined;
  const row = itemsOf([editFileItem({ translate: t, scope: stageScope('worktree'), state: { open: false, onToggle } })])[0]!;
  assert.equal(row.id, 'edit-inline');
  assert.equal(row.disabled, false);
  assert.equal(row.checked, false);
  // The row must drive THE toggle the caller passed, not a wrapper around it:
  // the menu and the toolbar button opening two different editor states is the
  // failure the one-factory design (FileMenuOptions.edit) exists to stop.
  assert.equal(row.onSelect, onToggle);
  // An enabled row carries no refusal sentence (D52③ binds the hint to the block).
  assert.equal(row.hint, undefined);
});

test('an open editor makes the edit row a checked toggle-out, still live', () => {
  // Closing must stay reachable from the menu: a checked-and-disabled row would
  // trap the editor open wherever the panel's own dismiss button is off-screen,
  // and a row that lost onSelect would leave `checked` pointing at a state the
  // user cannot leave.
  const onToggle = () => undefined;
  const row = itemsOf([editFileItem({ translate: t, scope: stageScope('worktree'), state: { open: true, onToggle } })])[0]!;
  assert.equal(row.checked, true);
  assert.equal(row.disabled, false);
  assert.equal(row.onSelect, onToggle);
});

test('a non-editable scope disables the edit row with the toolbar\'s own refusal', () => {
  // `staged` shows index bytes, not the working tree (lib/stageScope.ts), so the
  // save lane has nothing to write. The hint must be the SAME key the ✎ toolbar
  // button passes for this refusal — one block, two sentences, is the lie D52③
  // counts even when both sentences happen to be true.
  const row = itemsOf([
    editFileItem({
      translate: t,
      scope: stageScope('staged'),
      state: {
        open: false,
        onToggle: () => {
          throw new Error('a disabled row must not carry a reachable onSelect');
        },
      },
    }),
  ])[0]!;
  assert.equal(row.disabled, true);
  // Empty rather than a no-op: see the threeWayItem rule — an entry that cannot
  // run carrying nothing to run is the version no future menu host can misuse.
  assert.equal(row.onSelect, undefined);
  assert.equal(row.hint, 'inlineEdit.blockNotWorktree');
});

test('a surface reason outranks the generic scope sentence on the edit row', () => {
  // The threeWayItem convention: `blockedReason` arrives ALREADY TRANSLATED, so
  // the factory passes it through rather than feeding it back through `t`, and
  // prefers it over the scope string — a fact about the selection (a conflict, a
  // multi-file context) must not be buried under a sentence about the wrong axis.
  const row = itemsOf([
    editFileItem({
      translate: t,
      scope: stageScope('staged'),
      state: { open: false, blockedReason: 'inlineEdit.refuseNotText', onToggle: () => undefined },
    }),
  ])[0]!;
  assert.equal(row.disabled, true);
  assert.equal(row.hint, 'inlineEdit.refuseNotText');
  assert.equal(row.onSelect, undefined);
});

test('a surface reason still disables the edit row on an editable scope', () => {
  // The scope answering "yes" must not swallow a surface-level "no": the two
  // conditions are ORed in the factory, and losing the second would reopen the
  // row for the very state the surface just refused.
  const row = itemsOf([
    editFileItem({
      translate: t,
      scope: stageScope('worktree'),
      state: { open: false, blockedReason: 'inlineEdit.refuseNotText', onToggle: () => undefined },
    }),
  ])[0]!;
  assert.equal(row.disabled, true);
  assert.equal(row.hint, 'inlineEdit.refuseNotText');
  assert.equal(row.onSelect, undefined);
});

test('the file menu hosts the edit row exactly once, after the history row', () => {
  const onToggle = () => undefined;
  // A caller that omits `edit` (a surface that does not host the editor) renders
  // no row: an always-disabled row whose reason this file cannot compute is the
  // dead control the optional field was designed against.
  const base = {
    translate: t,
    scope: stageScope('worktree'),
    absent: false,
    untracked: false,
    onCopyPath: () => undefined,
    onReveal: () => undefined,
    onOpenEditor: () => undefined,
    onHistory: () => undefined,
    onAddToGitignore: () => undefined,
    onThreeWay: () => undefined,
  };
  const withoutEdit = fileMenuEntries(base);
  assert.equal(itemsOf(withoutEdit).some((entry) => entry.id === 'edit-inline'), false);

  // Worktree scope means `includable`, so the conditional block is on the table:
  // the factory appends the row once at the end of the file block, and a
  // copy-paste into either branch would double it. No id repeats anywhere in
  // the returned table.
  const withEdit = fileMenuEntries({ ...base, edit: { open: false, onToggle } });
  const ids = itemsOf(withEdit).map((entry) => entry.id);
  assert.equal(new Set(ids).size, ids.length, 'a duplicated id makes ContextMenu keys collide');
  assert.equal(ids.filter((id) => id === 'edit-inline').length, 1);
  // Position is part of the contract: the row sits with the live file actions,
  // directly after the history row (diffMenus.ts) — not in the disabled
  // line-block where the non-text rows are.
  assert.equal(ids.indexOf('edit-inline'), ids.indexOf('history') + 1);
  // The row the file menu shows runs the caller's toggle by identity, so the
  // non-text tab's only editor entry cannot fork into a second open path.
  assert.equal(byId(withEdit, 'edit-inline').onSelect, onToggle);
});

test('the ✎ toolbar button reflects the editor store, not local component state', () => {
  // If the button lit from a `useState` of its own, opening the editor from the
  // tab or header menu would leave it dark — the toolbar would deny what the
  // menu row shows as checked. The chain pinned is the whole path: store
  // subscription → the active tab's entry → `editActive` → the `active` prop.
  assert.match(diffArea, /const editors = useEditorStore\(\(state\) => state\.editors\);/);
  assert.match(diffArea, /const activeEditor = activeTab \? editors\[activeTab\.id\] : undefined;/);
  assert.match(diffArea, /const editActive = activeEditor !== undefined;/);
  assert.match(diffArea, /active=\{editActive\}/);
  // And the greying reads the capability table's axis, not a re-derived tab-kind
  // test — the same axis the menu factory gates on, so the two surfaces cannot
  // disagree about the same tab.
  assert.match(diffArea, /disabled=\{!scope\.editable\}/);
});

test('all three menu surfaces take the edit row from the one factory', () => {
  // Row ⑨ lives in one builder precisely so the tab, header and file menus of
  // the same file cannot disagree (DESIGN.md 4.10). The disagreement returns the
  // moment a surface hand-rolls its own row: pin that DiffArea defines the state
  // once, reads `open` off the SAME store object the toolbar chain above reads,
  // and spends it on exactly the three surfaces — two `editMenuRow(tab)` calls
  // (tabMenu + headerMenu) plus the file menu's `edit:` field.
  assert.equal((diffArea.match(/editMenuRow\(tab\)/g) ?? []).length, 2);
  assert.match(diffArea, /edit: editMenuState\(tab\)/);
  assert.match(diffArea, /open: editors\[tab\.id\] !== undefined/);
});

test('both stage buttons refuse to stage while the active editor is dirty', () => {
  // Staging reads the file as it is on disk; a dirty buffer holds newer bytes the
  // index would never record, so the buttons must grey BEFORE the click and name
  // what unblocks them. Both the hunk button and the line button — either writes
  // the index — and the dirty flag comes from the subscribed store object, not a
  // `getState()` snapshot that would keep a stale green button.
  assert.match(diffArea, /const activeEditDirty = activeEditor\?\.dirty === true;/);
  assert.match(diffArea, /disabled=\{!scope\.hunkStagable \|\| stagingPlan\.hunks\.length === 0 \|\| writing \|\| activeEditDirty\}/);
  assert.match(diffArea, /disabled=\{!scope\.lineWritable \|\| selectedLines\.size === 0 \|\| writing \|\| activeEditDirty\}/);
  // Each blocked button carries the dirty sentence as its hint: two stage buttons,
  // two uses of the key, and nothing else in this file consumes it.
  assert.equal((diffArea.match(/t\('inlineEdit\.blockStageWhileDirty'\)/g) ?? []).length, 2);
});

test('every close lane goes through the guard; the raw store closes live only inside it', () => {
  // One unguarded ✕ reintroduces the silent discard lib/editClose exists to stop.
  // Two-sided pin: each CloseRequest lane string DiffArea handles appears ONLY as
  // a closeTabsGuarded argument or as the helper's own dispatch comparison, and
  // each raw diffStore close call exists exactly once in the file — inside the
  // helper's onConfirmed — so no lane can call the store directly.
  for (const lane of ['tab-close-button', 'tab-middle', 'tab-menu', 'tab-others', 'tab-all']) {
    const total = (diffArea.match(new RegExp(`'${lane}'`, 'g')) ?? []).length;
    const guarded = (diffArea.match(new RegExp(`closeTabsGuarded\\('${lane}'`, 'g')) ?? []).length;
    const dispatch = (diffArea.match(new RegExp(`request === '${lane}'`, 'g')) ?? []).length;
    assert.ok(guarded > 0, `close lane '${lane}' never reaches the guard`);
    assert.equal(total, guarded + dispatch, `a '${lane}' close bypasses closeTabsGuarded`);
  }
  assert.match(diffArea, /const closeTabsGuarded = useCallback\([\s\S]*?guardedClose\(\{/);
  for (const rawCall of ['closeTab(subjectId)', 'closeOthers(subjectId)', 'closeAll(repoId)']) {
    assert.equal(diffArea.split(rawCall).length - 1, 1, `${rawCall} must exist only inside the guarded helper`);
  }
});

test('the dirty dot renders per tab and carries its flag as text, not only colour', () => {
  // The colour-blind rule: the unsaved-work mark must also say so to AT and on
  // hover, or a user who cannot tell the dot from its neighbours gets a silent
  // discard risk. Rendering from `editors[tab.id]` rather than the active tab's
  // state is what makes every tab show its OWN dirt, switched away from or not.
  assert.match(diffArea, /\{editors\[tab\.id\]\?\.dirty === true \? \(/);
  assert.match(diffArea, /className="ag-diff-tab-dirty" aria-label=\{t\('inlineEdit\.dirty'\)\} title=\{t\('inlineEdit\.dirty'\)\}/);
});

test('the diff\'s own menus stand down while the editor owns the surface', () => {
  // The panel replaces the diff ladder, so a menu built from the remembered
  // hover row would describe lines that are no longer on screen (2.12.8). The
  // early return must sit BEFORE the delegation entry point — a check buried
  // inside it would still let the keyboard-invoked (menu key) path through.
  assert.match(diffArea, /if \(editActive\) return;\s*openLineMenu\(event\);/);
});

test('every open editor stays mounted and only the active one is visible', () => {
  // The panel's text lives in the panel's component state. Unmounting it on a
  // tab switch would drop text the store still reports as dirty, so the close
  // guard would prompt about a buffer that is already gone. Pinned as the mount
  // set joining `tabs` (not `visibleTabs` — a tab switched away from still holds
  // text) with the store, one panel per entry, `visible` an equality test
  // against the active tab rather than a filter.
  assert.match(diffArea, /const editTabs = useMemo\([\s\S]*?return tabs\.filter\(\(tab\) => tab\.repoId === repoId && editors\[tab\.id\] !== undefined\);/);
  assert.match(diffArea, /editTabs\.map\(\(tab\) => \(\s*<InlineEditSurface/);
  assert.match(diffArea, /visible=\{activeTab\?\.id === tab\.id\}/);
});
