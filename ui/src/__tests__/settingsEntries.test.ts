/**
 * Contract guards for the app's two settings entry points (DESIGN.md D182).
 *
 * There is one settings document (`settings.json`) and now two gears that reach
 * it. Both facts are unpinnable by rendering in this harness (no layout, no
 * antd), and both are exactly the kind of decision a plausible-looking edit
 * breaks silently:
 *
 * 1. The branch rail's gear opens the pane's **own options menu** — it sits on
 *    the pane edge and now carries the pane's view options (spec 4.4 · D187:
 *    the gear no longer duplicates the title bar's route into the settings
 *    dialog, which is what D182's "settings" gear became overtaken by). A
 *    future edit that turns it back into a settings shortcut would add a dead
 *    duplicate of the title bar's gear.
 * 2. The title bar's gear is a **menu**: settings…, theme (three checked rows),
 *    language, reset layout, refresh. It lives among the git verbs, and its
 *    value is precisely what does *not* need the modal.
 * 3. Neither entry passes a `section`: the dialog's landing page is decided in
 *    one place (DialogHost's `?? 'appearance'`), not by whichever host happened
 *    to open it. The branch tree's own options (grouping, tags, click behavior)
 *    now live in its pane menu (spec 4.4 · D187) and never reach the settings
 *    dialog, so a host deciding the dialog page behind the user is still the
 *    thing a passing `section` would break.
 * 4. The rail's bottom group must re-declare `column`. It is a single flex
 *    child, so without it the two icons lay out as an inline row that overflows
 *    the 24px strip into the tree (the defect D182 fixed).
 *
 * Source assertions, same posture as list-nav-wiring: the rules are about which
 * code path the markup opens, and every one of them is a one-line regression.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const src = path.resolve(import.meta.dirname, '..');
const read = (...parts: string[]) => fs.readFileSync(path.resolve(src, ...parts), 'utf8');

const branchPane = read('components', 'log', 'BranchPane.tsx');
const titleBar = read('components', 'shell', 'TitleBar.tsx');
const dialogHost = read('components', 'shell', 'DialogHost.tsx');
const appCss = read('styles', 'app.css');

/** The body of `selector { ... }` (first occurrence), for CSS contract checks. */
function cssRule(source: string, selector: string): string {
  const start = source.indexOf(`${selector} {`);
  assert.ok(start >= 0, `${selector} is not declared at all`);
  const end = source.indexOf('}', start);
  assert.ok(end > start, `${selector} block is unterminated`);
  return source.slice(start, end);
}

/** The statements of one `case '<id>':` arm, up to the next case/`}`. */
function switchArm(source: string, id: string): string {
  const start = source.indexOf(`case '${id}':`);
  assert.ok(start >= 0, `no \`case '${id}'\` arm`);
  const rest = source.slice(start + `case '${id}':`.length);
  const next = rest.search(/\n\s*(case |default:|\})/);
  return next < 0 ? rest : rest.slice(0, next);
}

test("rail gear opens the branch pane's own options menu, not the settings dialog", () => {
  const arm = switchArm(branchPane, 'options');
  assert.match(arm, /openMenuForAnchor/);
  assert.match(arm, /buildBranchOptionsMenu/);
  // ⚙ 臂的三根接线（spec 4.4 · D187）逐一锚定：灰显来源必须是 store 的
  // `branchOptionsReadOnly`（不是按 isDetachedWindow 复推的字面量）；导航项的可用
  // 性必须绑 `currentHeadId !== null`；动词必须把 HEAD 的 tip OID 打进 detail 面板。
  // 最后一根若被换成语义空转（headAvailable: true + no-op），五个条目在 detached
  // 窗口里会显示可点，按下却静默蒸发——这正是「禁用并说明原因」要挡的缺陷。
  assert.match(arm, /readOnly:\s*branchOptionsReadOnly\b/);
  assert.match(arm, /headAvailable:\s*currentHeadId\b\s*!==\s*null\b/);
  assert.match(arm, /selectCommit\(\s*repoId\s*\?\?\s*''\s*,\s*currentHeadId\s*\)/);
  // 左栏不再有任何通往全局设置对话框的路径：那是标题栏齿轮的职责。
  // 注意 switchArm 在找不到分支时 assert.ok 抛错，所以这里用 doesNotMatch 整源判定，
  // 不要写 switchArm(branchPane, 'settings')（那会抛 "no `case 'settings'` arm"）。
  assert.doesNotMatch(branchPane, /case 'settings':/);
});

test('rail gear lets the dialog choose its landing page', () => {
  assert.doesNotMatch(
    branchPane,
    /kind:\s*'settings',\s*section:/,
    'a host passing `section` would decide the dialog page behind the user',
  );
});

test('title bar gear is the quick-action menu, in product order', () => {
  const start = titleBar.indexOf('const settingsMenu');
  assert.ok(start >= 0, 'settingsMenu is gone');
  const end = titleBar.indexOf('const branchMenu');
  assert.ok(end > start, 'settingsMenu block is unterminated');
  const menu = titleBar.slice(start, end);

  const order = ['settings', 'theme-light', 'theme-dark', 'theme-system', 'language', 'reset-layout', 'refresh'];
  let cursor = -1;
  for (const id of order) {
    const at = menu.indexOf(`id: '${id}'`);
    assert.ok(at > cursor, `entry \`${id}\` is missing or out of order`);
    cursor = at;
  }
  // The first row is the dialog, so the menu can never become a dead shortcut.
  assert.match(menu, /id: 'settings'[\s\S]{0,200}?openDialog\(\{\s*kind:\s*'settings'\s*\}\)/);
  // Theme rows report state: a checked flag fed by the live mode.
  assert.match(menu, /checked:\s*themeMode === 'light'/);
  assert.match(menu, /checked:\s*themeMode === 'dark'/);
  assert.match(menu, /checked:\s*themeMode === 'system'/);
  assert.doesNotMatch(menu, /kind:\s*'settings',\s*section:/);
});

test('one landing page, decided where the dialog is mounted', () => {
  assert.match(
    dialogHost,
    /section=\{dialog\?\.kind === 'settings' \? dialog\.section \?\? 'appearance' : 'appearance'\}/,
  );
});

test('rail bottom group re-declares a column so its icons stack', () => {
  const rule = cssRule(appCss, '.ag-branch-rail-tail');
  assert.match(rule, /display:\s*flex/);
  assert.match(rule, /flex-direction:\s*column/);
  assert.match(rule, /align-items:\s*center/);
  // The pin itself is the reason this block exists at all.
  assert.match(rule, /margin-top:\s*auto/);
});
