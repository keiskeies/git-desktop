/**
 * DOM behaviour suite: the mark-resolved gate on a `deleted_by_them` row.
 *
 * lib/__tests__/markResolvedGate.test.ts pins the lib-level composition
 * (predicate + translator calls). This suite closes the loop the source pin
 * cannot: the RENDERED menu item is really `aria-disabled`, its accessible name
 * really carries the guidance sentence built from the locale catalogs and
 * ROW_HINT_SEPARATOR, and clicking it dispatches NOTHING — the disabled guard
 * in ContextMenu.run() is the last line of defence and nothing upstream fires.
 *
 * The expected strings are recomputed from the catalogs (the same inputs the
 * component uses), never hard-coded English.
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import * as fx from '../../../__tests__/domFixture';
import type { ConflictState } from '../../../api/types';

const CONFLICT_ROW = {
  path: 'g.txt',
  kind: 'conflict',
  stage: 'unstaged',
  additions: 0,
  deletions: 0,
  conflict: 'deleted_by_them',
  // The engine's own DU/UD flag (types.ts: removalAllowed ⇔ deleted by one side).
  removalAllowed: true,
};

/**
 * The disabled hint exactly as the menu builds it: `CommitPanel.tsx:732` passes the
 * gated states to `markResolvedGuidance`, which joins the state tooltip with the
 * verbs that perform a direction (`acceptSideVerb` decides which side is content,
 * and the removal direction is always listed). Recomposing the parts here — state
 * hint plus one hand-picked verb — was the bug this helper removes: it invented a
 * hint the component never builds and passed for every state whose content side is
 * `ours`, because `deleted_by_them` gains `context.resolveWithOurs` before the
 * removal verb. Deriving it from the exported composer keeps one composition, the
 * same rule the lib-level suite pins at `markResolvedGate.test.ts:177`.
 */
function markResolvedHint(a: fx.AppModules, states: readonly ConflictState[]): string {
  const t = (key: string): string => String(a.i18n.i18n.t(key));
  return a.conflictOps.markResolvedGuidance(t, states);
}

/** `Mark Resolved (hint)` — the parenthetical shape `ContextMenu` renders for a disabled entry. */
function disabledItemName(a: fx.AppModules, states: readonly ConflictState[]): string {
  return `${a.locales.context.context_en.markResolved} (${markResolvedHint(a, states)})`;
}

async function openMenuForConflictRow(): Promise<{ mounted: fx.Mounted; a: fx.AppModules }> {
  await fx.seedState({ changes: [CONFLICT_ROW] });
  fx.resetInvocations();
  const a = await fx.app();
  a.contextMenu.closeMenu();
  const mounted = await fx.mountUi(<a.commitPanel.CommitPanel />);
  const checkbox = mounted.container.querySelector('input[aria-label="g.txt"]');
  assert.ok(checkbox, 'expected the conflict row to render');
  await fx.contextMenuClick(checkbox.closest('[role="treeitem"]') as HTMLElement);
  return { mounted, a };
}

test('deleted_by_them row renders a Mark Resolved item that is aria-disabled with the guidance hint', async () => {
  const { mounted, a } = await openMenuForConflictRow();
  try {
    const expectedHint = markResolvedHint(a, ['deleted_by_them']);
    const item = fx.queryOne('menuitem', { name: disabledItemName(a, ['deleted_by_them']) });
    assert.equal(item.getAttribute('aria-disabled'), 'true');
    assert.equal(item.getAttribute('title'), expectedHint);
    assert.match(item.className, /is-disabled/);
    // The hint is derived from the same composer the component calls, so equality
    // alone would also hold if that composer started returning the empty string —
    // which is the shape a regression in `markResolvedGuidance` actually takes
    // (a dropped verb, a state whose hint key stops resolving). Pin the content
    // the sentence exists to carry, from the catalogs rather than literals.
    const conflict = a.locales.conflict.conflict_en;
    const ctx = a.locales.context.context_en;
    assert.ok(expectedHint.includes(conflict.stateDeletedByThemHint), 'names which side deleted');
    assert.ok(expectedHint.includes(ctx.resolveWithOurs), 'names the content side that survives');
    assert.ok(expectedHint.includes(ctx.resolveByRemoval), 'names the removal direction');
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('clicking the disabled Mark Resolved entry dispatches no markResolved command', async () => {
  const { mounted, a } = await openMenuForConflictRow();
  try {
    const item = fx.queryOne('menuitem', { name: disabledItemName(a, ['deleted_by_them']) });
    await fx.click(item);
    await fx.click(item);
    const dispatches = fx.getInvocations().filter((record) => {
      const command = (record.args as { command?: { type?: string } }).command;
      return command?.type === 'markResolved';
    });
    assert.deepEqual(dispatches, [], 'a disabled menu entry must never reach the IPC seam');
    // The menu also must not have closed via the disabled run() path.
    assert.equal(fx.queryAll('menuitem').length > 0, true, 'menu still open after a disabled click');
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});

test('an ungated conflict state (both_modified) keeps Mark Resolved enabled and dispatches it on click', async () => {
  await fx.seedState({
    changes: [{
      path: 'h.txt', kind: 'conflict', stage: 'unstaged',
      additions: 1, deletions: 0, conflict: 'both_modified', removalAllowed: false,
    }],
  });
  fx.resetInvocations();
  const a = await fx.app();
  a.contextMenu.closeMenu();
  const mounted = await fx.mountUi(<a.commitPanel.CommitPanel />);
  try {
    const ctx = a.locales.context.context_en;
    const checkbox = mounted.container.querySelector('input[aria-label="h.txt"]');
    assert.ok(checkbox);
    await fx.contextMenuClick(checkbox.closest('[role="treeitem"]') as HTMLElement);
    // No parenthetical hint: enabled entries carry only the bare label.
    const item = fx.queryOne('menuitem', { name: ctx.markResolved });
    assert.equal(item.getAttribute('aria-disabled'), null);
    await fx.click(item);
    await fx.flush();

    // refreshRepoState fires further repo_dispatch calls afterwards
    // (identity/operationState); find THIS command, not the last invoke.
    const call = fx.getInvocations().find((record) => {
      const command = (record.args as { command?: { type?: string } }).command;
      return command?.type === 'markResolved';
    });
    assert.ok(call, 'expected a repo_dispatch invoke');
    const { requestId, ...rest } = call.args as Record<string, unknown>;
    assert.deepEqual(rest, { command: { type: 'markResolved', repoId: fx.TEST_REPO_ID, paths: ['h.txt'] } });
    assert.match(String(requestId), /^main-\d+$/);
  } finally {
    a.contextMenu.closeMenu();
    mounted.unmount();
  }
});
