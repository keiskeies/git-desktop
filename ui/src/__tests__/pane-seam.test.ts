/**
 * Pane-seam contract (DESIGN.md D187): the seam between the three panes takes
 * the panel surface in dark and stays a visible gutter in light, the pane cards
 * drop their card look, and the header gradient gains a downward fade onto the
 * chrome below it.
 *
 * Why this test reads the stylesheets off disk instead of asserting through
 * anything else: tokens.css and app.css are the only source of paint here, and
 * everything below is a hard surface fact, not a taste. Everything the brief
 * lists as preserved stays untouched by design. The dark seam flipped from
 * panel to chrome in D204 (the user read the fused dark seam as the header
 * glued to the content); the flip is asserted here so it cannot silently flip
 * back.
 *
 * It fails when:
 *  - `--ag-seam-bg` is a colour literal instead of an alias, or either theme
 *    aliases anything other than chrome (D204: both themes keep the seam
 *    visible — dark fused it into the panel and read as "header glued to the
 *    content"; the fix is the same chrome alias light already uses);
 *  - the workspace paints the seam without `background-clip: content-box` —
 *    that clip is the whole mechanism (DESIGN.md 4.1): paint only the content
 *    box so the outer 6px padding keeps showing `.ag-app`'s chrome. Miss the
 *    clip and the window frame (an explicit anti-goal, DESIGN.md 3) gets
 *    painted over by the seam background;
 *  - the three card consumers read `--ag-card-radius`/`--ag-shadow-card`;
 *  - the header fade points anywhere but `--ag-chrome-bg` (the fade's target is
 *    pinned by the contrast argument in DESIGN.md 4.3), or the horizontal
 *    `--ag-titlebar-bg` layer disappears;
 *  - the split-handle grip loses its `--ag-border` paint (the mechanism that
 *    keeps a dark seam seekable on hover, DESIGN.md D187).
 */
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

const APP_CSS = fs.readFileSync(path.resolve(import.meta.dirname, '../styles/app.css'), 'utf8');
const TOKENS_CSS = fs.readFileSync(path.resolve(import.meta.dirname, '../theme/tokens.css'), 'utf8');

/** Block comments only — `//` is not a CSS comment (same rule as check-styles.mjs). */
const stripComments = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, '');

/** The rule block whose selector matches `re`, verbatim (comments included). */
function cssRule(text: string, re: RegExp): string {
  const stripped = stripComments(text);
  for (const block of stripped.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (re.test(block[1].trim())) return `{${block[2].trim()}}`;
  }
  throw new Error(`no app.css rule matches ${re}`);
}

/** One ruleset's declarations, keyed by property. A `.ag-workspace` has one rule. */
const declsOf = (rule: string) => new Map(
  [...rule.matchAll(/([\w-]+)\s*:\s*([^;{}]+);/g)].map((m) => [m[1].trim(), m[2].replace(/\s+/g, ' ').trim()]),
);

const root = cssRule(TOKENS_CSS, /^:root$/);
const dark = cssRule(TOKENS_CSS, /^\[data-theme='dark'\]$/);
const workspace = cssRule(APP_CSS, /^\.ag-workspace$/);
const header = cssRule(APP_CSS, /^\.ag-header$/);
const grip = cssRule(APP_CSS, /^\.ag-split-grip$/);

test('pane seam: --ag-seam-bg aliases chrome in both themes', () => {
  assert.doesNotMatch(root, /--ag-seam-bg:\s*#[0-9a-f]{3,8}\s*;/, 'the seam token is a colour literal, not an alias');
  assert.doesNotMatch(dark, /--ag-seam-bg:\s*#[0-9a-f]{3,8}\s*;/, 'the dark seam token is a colour literal, not an alias');
  assert.match(root, /--ag-seam-bg:\s*var\(--ag-chrome-bg\)\s*;/);
  assert.match(dark, /--ag-seam-bg:\s*var\(--ag-chrome-bg\)\s*;/);
});

test('pane seam: the workspace paints only its content box', () => {
  assert.match(workspace, /background:\s*var\(--ag-seam-bg\)\s*;/);
  assert.match(workspace, /background-clip:\s*content-box\s*;/);
});

test('pane seam: the three card consumers no longer read the card look', () => {
  // 三个面板类没有专属的占位规则（那组圆角/阴影早已删光成空壳），所以不锚
  // `cssRule(APP_CSS, /\.ag-commit-panel,/)` —— 那在规则不存在时会 throw。改为钉
  // 真正的不变量：任何选择子提到三者之一的规则，都不得声明卡片半径或卡片阴影。
  // 提交面板收起时代存在的第四条卡片消费者（`.ag-panel-rail`）已随收起功能
  // 一并移除，这里只钉剩下的三个。
  // 冒犯检查特意不锚前导点，让 `.ag-commit-panel .ant-btn` 这种子选择子也落入
  // 同一把钳；`-` 字母类前缀不可能拼出这组类名，不会误伤。
  const lastCard = (source: string) => {
    const re = /--ag-(?:card-radius|shadow-card)/g;
    let hit: string | null = null;
    let m: RegExpExecArray | null;
    while ((m = re.exec(source)) !== null) hit = `${m[0]}@${m.index}`;
    return hit;
  };
  for (const re of [/\.ag-commit-panel/, /\.ag-diff-area/, /\.ag-gitlog-window/]) {
    for (const block of stripComments(APP_CSS).matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      if (re.test(block[1].trim())) {
        assert.equal(lastCard(block[2]), null, `${block[1].trim()} still reads a card token in {${block[2].trim()}}`);
      }
    }
  }
});

test('pane seam: the header gradient fades downward onto chrome', () => {
  // 必须锚定 stop 的顺序：180deg 的淡出要在当前面板之下朝 chrome 落，错序
  // （transparent 收尾）会把淡出放回顶边、在工作区起点留下一块不淡出的 wash 色，方向反了。
  // 同时 `[^)]*` 过不了 rgb(0 0 0 / 0%)，这里直接按 app.css 实际写的有序二元组。
  assert.match(
    header,
    /linear-gradient\(\s*180deg,\s*transparent\s+0%,\s*var\(--ag-chrome-bg\)\s+100%\s*\)/,
  );
  assert.match(header, /var\(--ag-titlebar-bg\)/);
});

test('pane seam: the split-handle grip keeps its border paint (Review Focus 5)', () => {
  const styles = declsOf(grip);
  assert.equal(styles.get('background'), 'var(--ag-border)');
});
