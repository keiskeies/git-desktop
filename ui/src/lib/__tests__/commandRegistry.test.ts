/**
 * Contract tests for commandRegistry.ts (DESIGN.md 2.9.3 「技术」 command
 * registry; 2.12.8 测试: 每个上下文的菜单快照 — 项、顺序、禁用原因).
 *
 * What each assertion falsifies:
 * - the id-coverage test fails if the registry gains an id the `PaletteCommandId`
 *   union (and therefore the consumer's executor map) does not have, or the
 *   union outlives a deleted command — the palette would render a command no
 *   executor can run;
 * - the catalog tests fail if a labelKey or reason key is renamed in code but
 *   not in one locale — check-i18n's literal scan CANNOT see through
 *   `(ctx) => (ctx.x ? 'a' : 'b')` guards consistently, so this closes the
 *   indirection hole in BOTH locales (same reasoning as stageScope.test.ts);
 * - the availability tests fail if a guard flips without the state change that
 *   would justify it, or if a disabled command drops out of the resolved list
 *   instead of staying visible with its reason (DESIGN.md 2.9.3: 置灰并显示原因,
 *   never hidden);
 * - the shortcut tests fail if the displayed column stops tracking
 *   lib/shortcuts (the registry derives it from the binding table now — a
 *   hand-written string drifting from the real binding is the bug that created
 *   the table), or if a binding is spelled `Cmd+` or lowercase — the registry
 *   stores the platform-neutral `Ctrl` form and lib/platform renders Cmd on
 *   macOS, so a baked `Cmd+` would double-translate.
 *
 * No `harness.mjs` import on purpose: commandRegistry must import cleanly in
 * plain node with no window shim — that is the module's purity contract.
 */
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  PALETTE_COMMANDS,
  resolvePaletteCommands,
  detachedRefusalFor,
  type PaletteCommandId,
  type PaletteContext,
  type PaletteGroup,
} from '../commandRegistry';
import { SHORTCUTS, shortcutForCommand } from '../shortcuts';
import { HUNK_WRITE_UNSUPPORTED_SCOPE } from '../stageScope';
import { palette_en, palette_zh } from '../../i18n/locales/palette';
import { commit_en, commit_zh } from '../../i18n/locales/commit';
import { shortcuts_en, shortcuts_zh } from '../../i18n/locales/shortcuts';
import { shell_en, shell_zh } from '../../i18n/locales/shell';
import { diff_en, diff_zh } from '../../i18n/locales/diff';

const identity = (key: string): string => key;

const ALL_ON: PaletteContext = {
  hasRepo: true,
  hasActiveDiff: true,
  showIgnored: true,
  threeWayStagable: true,
  hunkWritable: true,
  hunkDirection: 'stage',
};
const ALL_OFF: PaletteContext = {
  hasRepo: false,
  hasActiveDiff: false,
  showIgnored: false,
  threeWayStagable: false,
  hunkWritable: false,
  hunkDirection: null,
};
/**
 * A detached Diff pane with everything it can have (DESIGN.md 缺口二): a repository
 * open, a diff on screen, and the ignored flag left ON on purpose — because it is
 * application state shared with the main window, so a pane really can read it as
 * true while the components it describes are absent. That combination is exactly
 * what the detached guards exist to catch, and a fixture that left it false would
 * pass while the guard was unreachable.
 */
const DETACHED: PaletteContext = { ...ALL_ON, detached: true };

/**
 * The complete detached-pane refusal map: command id → the reason key it must cite
 * (DESIGN.md 缺口二). One constant read by BOTH the palette test and the keyboard test
 * below, because the whole claim being tested is that the two surfaces state one rule —
 * a second literal list would be exactly the drift those tests exist to catch. Grouped by
 * *which surface this window does not mount*, not by command, so an addition has to be
 * justified against a surface rather than against a neighbouring row.
 */
const DETACHED_REFUSALS: readonly (readonly [PaletteCommandId, string])[] = [
  // No commit panel: the change tree, the message box, the options button, the
  // rollback dialog and the ignore list all live there.
  ['rollback', 'palette.detachedNoCommitPanel'],
  ['expand', 'palette.detachedNoCommitPanel'],
  ['collapse', 'palette.detachedNoCommitPanel'],
  ['group-dir', 'palette.detachedNoCommitPanel'],
  ['group-module', 'palette.detachedNoCommitPanel'],
  ['focus-commit', 'palette.detachedNoCommitPanel'],
  ['toggle-ignored', 'palette.detachedNoCommitPanel'],
  ['open-commit-options', 'palette.detachedNoCommitPanel'],
  // No tab strip: nothing to attach a repository to.
  ['open', 'palette.detachedSingleComparison'],
  ['clone', 'palette.detachedSingleComparison'],
  ['init', 'palette.detachedSingleComparison'],
  // No status bar: that is where the task centre is anchored (2.9.8).
  ['task-center', 'palette.detachedNoTaskCenter'],
  // The session is shared with the main window (DESIGN.md 4.7), so this window
  // closing the repository would take it away from the window that owns it.
  ['close-repo', 'palette.detachedSharedSession'],
];

/** Mirrors `PaletteCommandId`. tsc fails to compile this object if the union changes; the test below then fails if the registry drifts from it. */
const UNION_IDS: Record<PaletteCommandId, true> = {
  open: true,
  clone: true,
  init: true,
  fetch: true,
  'fetch-all': true,
  pull: true,
  push: true,
  refresh: true,
  rollback: true,
  stash: true,
  'worktree-add': true,
  'new-branch': true,
  'new-tag': true,
  remotes: true,
  'op-history': true,
  'show-reflog': true,
  'apply-patch': true,
  'edit-gitignore': true,
  'edit-exclude': true,
  'git-console': true,
  'interactive-rebase': true,
  'goto-ref': true,
  'stage-hunks': true,
  'toggle-blame': true,
  'task-center': true,
  expand: true,
  collapse: true,
  'group-dir': true,
  'group-module': true,
  'focus-commit': true,
  'focus-search': true,
  'toggle-ignored': true,
  'reset-layout': true,
  settings: true,
  'theme-light': true,
  'theme-dark': true,
  'theme-system': true,
  language: true,
  'log-tab': true,
  'worktree-tab': true,
  'submodule-tab': true,
  'lfs-tab': true,
  'close-diff': true,
  'close-repo': true,
  'open-palette': true,
  'open-commit-options': true,
  'compare-three-way': true,
};

const GROUPS: readonly PaletteGroup[] = ['git', 'view', 'settings'];

/** Every i18n key a command can render as its title, across both context extremes. */
function labelKeysOf(id: PaletteCommandId): string[] {
  const def = PALETTE_COMMANDS.find((c) => c.id === id);
  assert.ok(def, `registry must contain ${id}`);
  if (typeof def.labelKey === 'string') return [def.labelKey];
  return [def.labelKey(ALL_ON), def.labelKey(ALL_OFF)];
}

/** The title key for one specific context — `labelKeysOf` only covers the two extremes. */
function labelKeyOfWith(id: PaletteCommandId, patch: Partial<PaletteContext>): string {
  const def = PALETTE_COMMANDS.find((c) => c.id === id);
  assert.ok(def, `registry must contain ${id}`);
  assert.ok(typeof def.labelKey !== 'string', `${id} has a static title, so a patched context cannot change it`);
  return def.labelKey({ ...ALL_ON, ...patch });
}

/** The reason key a guard produces when it fires, or undefined when the guard never fires. */
function reasonKeyWhenDisabled(id: PaletteCommandId, ctx: PaletteContext): string | undefined {
  const def = PALETTE_COMMANDS.find((c) => c.id === id);
  assert.ok(def, `registry must contain ${id}`);
  return def.disabled?.(ctx);
}

const catalogs = {
  palette: { en: palette_en, zh: palette_zh },
  commit: { en: commit_en, zh: commit_zh },
  // Namespaces the binding table labels its rows with — the registry now
  // derives its shortcut column from that table, so its key audit has to see
  // these catalogs too.
  shortcuts: { en: shortcuts_en, zh: shortcuts_zh },
  shell: { en: shell_en, zh: shell_zh },
  diff: { en: diff_en, zh: diff_zh },
} as const;

/** Resolve `namespace.key` against BOTH locale catalogs; a key outside the scanned namespaces fails loudly. */
function assertKeyInBothLocales(key: string, what: string) {
  const dot = key.indexOf('.');
  assert.ok(dot > 0, `${what}: key "${key}" must be namespaced (namespace.key)`);
  const ns = key.slice(0, dot) as keyof typeof catalogs;
  const catalog = catalogs[ns];
  assert.ok(catalog, `${what}: no catalog registered for namespace "${ns}" in this test`);
  const leaf = key.slice(dot + 1);
  assert.ok(leaf in catalog.en, `${what}: "${key}" missing from en-US`);
  assert.ok(leaf in catalog.zh, `${what}: "${key}" missing from zh-CN`);
}

test('ids are unique and exactly the PaletteCommandId union', () => {
  const ids = PALETTE_COMMANDS.map((c) => c.id);
  assert.equal(new Set(ids).size, ids.length, 'every id appears once');
  assert.deepEqual([...ids].sort(), Object.keys(UNION_IDS).sort(), 'registry ids and the id union must be the same set');
});

test('the documented inventory holds: 47 commands, 24 git / 18 view / 5 settings', () => {
  // The module header claims these counts; this pins the claim so a future
  // add/remove updates header and test together. 44 = the pre-registry hand-
  // written 42 plus the two commands lib/shortcuts.ts proved existed (the
  // palette's own Ctrl+Shift+P, and the Ctrl+O commit-options button); 45 adds
  // the 3-way staging editor (DESIGN.md 2.11.2), whose menus already existed but
  // which had no keyboard-reachable entry point; 47 adds the two ignore-file
  // editors (2.11.1 「编辑入口」, gap ④) — two rather than one because a palette
  // entry has no selection to route, so the file has to be named by the command;
  // 48 adds the LFS tab command (D88), the same "surface lacked the entry point"
  // class as the worktree/submodule tab rows above; the count then drops by one
  // when the commit panel stops being collapsible and takes its toggle command
  // down with it (the rail, the view-menu item and the setting that restored it
  // all went with it). The count then drops by one again when the duplicate Git
  // tab goes — the Log tab renders the identical three-column body (D165 made the
  // two indistinguishable), so 「显示 Git 标签」 answered the same question twice.
  const byGroup = GROUPS.map((g) => [g, PALETTE_COMMANDS.filter((c) => c.group === g).length] as const);
  assert.equal(PALETTE_COMMANDS.length, 47);
  assert.deepEqual(Object.fromEntries(byGroup), { git: 24, view: 18, settings: 5 });
});

test('every command has one of the three DESIGN.md 2.9.3 groups', () => {
  for (const def of PALETTE_COMMANDS) {
    assert.ok(GROUPS.includes(def.group), `${def.id}: group "${def.group}" is not git/view/settings`);
  }
});

test('every label key exists in BOTH locales (static and context-switched titles)', () => {
  for (const def of PALETTE_COMMANDS) {
    for (const key of labelKeysOf(def.id)) {
      assertKeyInBothLocales(key, `${def.id} label`);
    }
  }
});

test('every disabled-reason key exists in BOTH locales', () => {
  for (const def of PALETTE_COMMANDS) {
    if (!def.disabled) continue;
    // A guard has to fire in at least ONE of the two window roles. `ALL_OFF` fires
    // every state guard by construction (hasRepo/hasActiveDiff all false);
    // `DETACHED` is the only context the four pane guards can ever fire in,
    // so probing the all-off context alone would call them dead code — and, worse,
    // a guard someone narrowed to "detached only" would slip past with an unlisted
    // key. Both are probed and the key checked in both locales.
    const key = def.disabled(ALL_OFF) ?? def.disabled(DETACHED);
    assert.ok(key, `${def.id}: guard fires in no context, so it is dead code`);
    assertKeyInBothLocales(key, `${def.id} reason`);
  }
});

test('displayed shortcuts come from the binding table: neutral Ctrl spelling, bound commands only', () => {
  // The column used to be hand-written strings on the defs; the drift this
  // fixes (`open` advertising Ctrl+O that no code pressed) is exactly what the
  // agreement assertions below make impossible.
  const resolved = resolvePaletteCommands(ALL_ON, identity);
  const byId = new Map(resolved.map((c) => [c.id, c.shortcut]));
  assert.equal(byId.get('open'), undefined, 'Open repository has no binding, so it shows none');
  assert.equal(byId.get('open-commit-options'), 'Ctrl+O', 'the chord Ctrl+O has always pressed');
  assert.equal(byId.get('open-palette'), 'Ctrl+Shift+P', 'the palette keys itself; once bound but listed nowhere');
  assert.equal(byId.get('pull'), 'Ctrl+T');
  assert.equal(byId.get('push'), 'Ctrl+Shift+K');
  assert.equal(byId.get('refresh'), 'F5', 'the one functional key');
  assert.equal(byId.get('focus-commit'), 'Ctrl+K');
  assert.equal(byId.get('focus-search'), 'Ctrl+F');
  assert.equal(byId.get('group-dir'), 'Ctrl+P');
  assert.equal(byId.get('group-module'), 'Ctrl+M');
  assert.equal(byId.get('close-diff'), 'Ctrl+W');
  for (const command of resolved) {
    assert.equal(command.shortcut, shortcutForCommand(command.id), `${command.id}: display must track the table`);
    if (command.shortcut === undefined || command.shortcut === 'F5') continue;
    assert.ok(
      /^Ctrl\+(?:Shift\+)?[A-Z]$/.test(command.shortcut),
      `${command.id}: "${command.shortcut}" is not Ctrl+[Shift+]Key`,
    );
    assert.ok(!/Cmd|Command/i.test(command.shortcut), `${command.id}: platform-specific spelling must not be baked in`);
  }
});

test('every binding-table label key exists in BOTH locales (the table feeds this registry now)', () => {
  for (const binding of SHORTCUTS) {
    assertKeyInBothLocales(binding.labelKey, `shortcut ${binding.id} label`);
  }
});

test('no repository: every repo-bound command is disabled with palette.needsRepo', () => {
  const repoBound: PaletteCommandId[] = [
    'worktree-add',
    'op-history',
    'show-reflog',
    'apply-patch',
    // Gap ④: both editor entries address a file inside a repository, so with no
    // repository open there is nothing to open — the same reason every other
    // repo-bound command gives.
    'edit-gitignore',
    'edit-exclude',
    'git-console',
    'interactive-rebase',
    'goto-ref',
  ];
  for (const id of repoBound) {
    assert.equal(reasonKeyWhenDisabled(id, ALL_OFF), 'palette.needsRepo', `${id} must cite needsRepo without a repo`);
    assert.equal(reasonKeyWhenDisabled(id, ALL_ON), undefined, `${id} must run once a repo is open`);
  }
  // Commands that do not need a repo must NOT claim it (a wrong reason is a bug too).
  for (const id of ['clone', 'init', 'open', 'settings', 'reset-layout'] as PaletteCommandId[]) {
    assert.equal(reasonKeyWhenDisabled(id, ALL_OFF), undefined, `${id} works with no repository open`);
  }
});

test('detached Diff window: the refusal map is exactly the surfaces this window does not mount', () => {
  // DESIGN.md 缺口二. Written as an exhaustive pair of lists rather than spot-checks,
  // because the failure mode this guards is drift in either direction: a row that
  // silently no-ops (missing refusal — the palette ran, nothing on screen answers)
  // and a row that lies (extra refusal — a command that works is greyed out with a
  // sentence about a surface it does not need). Adding a command to the registry has
  // to land in exactly one of the two sides, which is what makes the map audited
  // rather than incidental. `byId` is the resolved list the palette would render, so
  // the liveness half of the claim is checked on rendered rows, not on the definition.
  const byId = new Map(resolvePaletteCommands(DETACHED, identity).map((c) => [c.id, c]));
  const refused = new Map<PaletteCommandId, string>(DETACHED_REFUSALS);
  for (const [id, key] of refused) {
    assert.equal(reasonKeyWhenDisabled(id, DETACHED), key, `${id} must refuse with the pane's own sentence`);
    // The same row as the palette renders it: still in the list, carrying that reason
    // untranslated (2.9.3 置灰并显示原因, never hidden).
    assert.equal(byId.get(id)?.reason, key, `${id} must render greyed with '${key}'`);
    // …and must NOT refuse in a normal window: a refusal that leaks into the primary
    // window would grey out a working command for every user.
    assert.equal(reasonKeyWhenDisabled(id, ALL_ON), undefined, `${id} is available in the main window`);
  }
  const live = PALETTE_COMMANDS.map((def) => def.id).filter((id) => !refused.has(id));
  for (const id of live) {
    assert.equal(
      reasonKeyWhenDisabled(id, DETACHED),
      undefined,
      `${id} must stay usable in a detached pane (add it to the refusal map if that is wrong)`,
    );
    assert.equal(byId.get(id)?.reason, undefined, `${id} must render as a runnable row`);
  }
  // Three named checks inside the "live" set, because they are the ones a reader
  // would guess wrongly about — and one cross-check that the shared-session guard
  // is a *window* rule and not a stray repository check.
  assert.equal(
    reasonKeyWhenDisabled('close-repo', ALL_OFF),
    undefined,
    'close-repo must stay usable for a tab whose path could not be opened (5.10)',
  );
  assert.equal(
    reasonKeyWhenDisabled('close-diff', { ...ALL_ON, detached: false }),
    undefined,
    'close-diff is per-window state: live in both roles',
  );
  assert.ok(
    PALETTE_COMMANDS.some((def) => def.id === 'log-tab') && byId.get('log-tab')?.reason === undefined,
    'the Log rows stay live: GitLogWindow mounts in the pane',
  );
  assert.ok(
    PALETTE_COMMANDS.some((def) => def.id === 'stage-hunks') && byId.get('stage-hunks')?.reason === undefined,
    'hunk staging stays live: refusing it would deny the pane its own column',
  );
});

test('the keyboard hub refuses exactly what the palette greys, by deriving it (缺口二)', () => {
  // App.tsx does not keep its own list of chords to refuse in a detached pane — it asks
  // `detachedRefusalFor` for the registry's answer. That is only honest if the function
  // returns the SAME key the palette row shows, for the SAME rows; the two failure modes
  // are a chord that silently no-ops while its palette row is grey (missing) and a chord
  // that scolds the user while its palette row runs (extra). Asserted pair-by-pair
  // against the refusal map above rather than against a second literal list, so this
  // cannot drift from the matrix it claims to mirror.
  for (const [id, key] of DETACHED_REFUSALS) {
    assert.equal(detachedRefusalFor(id), key, `${id}: the chord must state the palette's reason`);
    assert.equal(reasonKeyWhenDisabled(id, DETACHED), key, `${id}: the palette row agrees`);
  }
  const refusedIds = new Set(DETACHED_REFUSALS.map(([id]) => id));
  for (const def of PALETTE_COMMANDS) {
    if (refusedIds.has(def.id)) continue;
    assert.equal(detachedRefusalFor(def.id), undefined, `${def.id} keeps its chord in a pane`);
  }
  // The state-shaped reasons must never come out of this function. `DETACHED_PANE_CONTEXT`
  // is the pane's BEST case (the shared flags left ON), so if that record cannot produce
  // 「请先展开提交面板」 or 「请先打开仓库」, no real pane state can — a key is never
  // allowed to blame the user for something this window cannot change. The allowed set is
  // read off DETACHED_REFUSALS rather than as a bare namespace prefix: the prefix is not
  // a key any locale defines, and check-i18n.mjs scans test sources too, so a
  // prefix-shaped literal demands Chinese copy for a string the product never shows.
  const paneKeys = new Set(DETACHED_REFUSALS.map(([, key]) => key));
  for (const id of PALETTE_COMMANDS.map((def) => def.id)) {
    const key = detachedRefusalFor(id);
    assert.ok(
      key === undefined || paneKeys.has(key),
      `${id} leaks the non-pane reason '${key ?? ''}'`,
    );
  }
  // An unknown id answers "no refusal": the hub passes the binding table's optional
  // `commandId`, and a key without a palette twin (zoom, arrows, `?`) must stay live.
  assert.equal(detachedRefusalFor('no-such-command'), undefined);
});

test('no active diff: toggle-blame cites palette.noDiff and runs with one', () => {
  assert.equal(reasonKeyWhenDisabled('toggle-blame', { ...ALL_ON, hasActiveDiff: false }), 'palette.noDiff');
  assert.equal(reasonKeyWhenDisabled('toggle-blame', ALL_ON), undefined);
});

test('compare-three-way: two different dead ends, two different reasons', () => {
  // The order is the point: with no diff at all the scope question is not yet
  // askable, so claiming "this scope is a historical view" would be a confident
  // wrong answer about a file that does not exist on screen.
  assert.equal(reasonKeyWhenDisabled('compare-three-way', { ...ALL_ON, hasActiveDiff: false }), 'palette.noDiff');
  assert.equal(
    reasonKeyWhenDisabled('compare-three-way', { ...ALL_ON, threeWayStagable: false }),
    'diff.threeWayUnsupportedScope',
  );
  assert.equal(reasonKeyWhenDisabled('compare-three-way', ALL_ON), undefined);
});

test('stage-hunks: same two dead ends as 3-way, plus a direction-switched title', () => {
  // Mirrors `compare-three-way` deliberately: both entries write the index, so
  // both must refuse a historical tab for the scope reason and a closed viewer
  // for the no-file reason — and the hunk one additionally cannot claim
  // `palette.needsRepo`, because with no repository there is no diff either and
  // `palette.noDiff` is the true first refusal.
  assert.equal(reasonKeyWhenDisabled('stage-hunks', { ...ALL_ON, hasActiveDiff: false }), 'palette.noDiff');
  assert.equal(
    reasonKeyWhenDisabled('stage-hunks', { ...ALL_ON, hunkWritable: false }),
    HUNK_WRITE_UNSUPPORTED_SCOPE,
  );
  assert.equal(reasonKeyWhenDisabled('stage-hunks', ALL_ON), undefined);
  // The unstage direction is a different command with a different operand, so the
  // palette must not print the stage wording on it (and the neutral legacy title
  // only survives where there is no direction, i.e. nowhere today).
  assert.deepEqual(
    [
      ...labelKeysOf('stage-hunks'),
      labelKeyOfWith('stage-hunks', { hunkDirection: 'unstage' }),
    ].sort(),
    ['diff.stageHunks', 'diff.unstageHunks', 'palette.stageIncludedHunks'].sort(),
  );
});

test('context-switched titles actually switch keys', () => {
  assert.deepEqual(labelKeysOf('toggle-ignored').sort(), ['palette.hideIgnored', 'palette.showIgnored'].sort());
});

test('disabled commands stay visible: resolution never drops a command, in any context', () => {
  // DESIGN.md 2.9.3: 置灰并显示原因 — the list shape is invariant across contexts.
  for (const ctx of [ALL_ON, ALL_OFF, { ...ALL_OFF, hasRepo: true }]) {
    const resolved = resolvePaletteCommands(ctx, identity);
    assert.equal(resolved.length, PALETTE_COMMANDS.length, 'every command stays in the list');
    assert.deepEqual(resolved.map((c) => c.id), PALETTE_COMMANDS.map((c) => c.id), 'and in registry order');
  }
});

test('resolution with the identity translate yields keys; with a real translate yields labels', () => {
  const keys = resolvePaletteCommands(ALL_OFF, identity);
  const blame = keys.find((c) => c.id === 'toggle-blame');
  assert.equal(blame?.reason, 'palette.noDiff', 'identity translate keeps the key visible — what the guards store');
  const prefixed = resolvePaletteCommands(ALL_OFF, (k) => `[${k}]`);
  assert.equal(prefixed.find((c) => c.id === 'open')?.label, '[palette.openRepo]');
  assert.ok(!('reason' in (prefixed.find((c) => c.id === 'open') ?? {})), 'an available command carries no reason key at all');
});
