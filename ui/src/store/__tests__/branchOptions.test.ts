/**
 * 分支面板四类偏好的持久化契约（spec 4.4 · D187「分支面板选项菜单」）。
 *
 * 形状定义和读盘合并（逐字段裁决）都在 lib/branchOptions.ts（Task 3 的纯模块，
 * 真值表在那里无 DOM 也能直接断言）；store 层不可分割、也最容易悄悄改坏的是
 * 两处：模块体的**读盘初值**一行（`readJson` → `normalizeBranchOptions`）与
 * `patch`（能当场生效而不落盘的写、或落盘了但读回不对劲的写）。初值之路必须
 * fresh import 亲走——直调 lib 的 normalize 会放过「store 根本不归一化」的退化。
 * 本文件逐条钉——
 *
 * 1. 落盘必须是一次整包写。`ai-git.branchOptions` 是独立新键（spec 4.4，不进
 *    `ai-git.logOptions`），但整包语义仍在：逐字段读回的偏好必须与最后勾选态
 *    等价，前一次 patch 留下的字段不能在后续 patch 里被默认值顶掉。
 * 2. 损坏的存储值不能把面板带崩。normalizeBranchOptions 逐字段回默认——
 *    初值（读盘）与 patch（合并）两条路都必须走它（spec 4.4 / D128「损坏即提示
 *    重置」由设置文档独担，面板偏好静默回默认）。
 * 3. detached 窗口在 store 门前就拒绝写入（判断 4）。storage.ts:40 在 detached
 *    里 return 掉所有写入，但让 UI 当场生效、重启蒸发正是 Review Focus 4 禁止
 *    的失败模式——菜单在 detached 里由 readOnly 整窗置灰（branchOptions.ts），
 *    `patch` 自身必须在 readOnly 时**先**早退、连 writeJson 都不碰。
 *
 * `readOnly` 是 store 自己的字段、`patch` 读 `get().readOnly`，所以 detached 这条路
 * 在 harness 里**跑得出来**——直接把该位置真即可，不必退化成只读源码。窗口角色本身
 * （`isDetachedWindow()` 在无 Tauri 的 harness 里恒 false）不是本轮要钉的东西，
 * 「角色→readOnly」那一步由 store 初值一行直读，无需接线测试。
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { BRANCH_OPTIONS_KEY, DEFAULT_BRANCH_OPTIONS } from '../../lib/branchOptions';

const KEY = BRANCH_OPTIONS_KEY;

/** fresh 实例的类型（与顶层 store 已导出的同形）；只用类型、不产生运行时导入。 */
type BranchOptionsStore = typeof import('../branchOptions').useBranchOptions;

// 每次调用给一个互不相同的模块 URL，fresh import 才能真·重跑模块体
// （test-loader.mjs 的 `?query` 是模块注册表换新器，见其 resolve 注释）。
let probeSeq = 0;

/** 铺好种子再 fresh import：store 的初值判定（读盘 → normalize）在模块体里亲跑，
    那才是契约本尊——顶层 import 的模块早早取过初值，之后断言的都是补丁结果、
    钉不住初值之路。 */
async function sealedStore(seed: string | null): Promise<BranchOptionsStore> {
  if (seed === null) window.localStorage.removeItem(KEY);
  else window.localStorage.setItem(KEY, seed);
  probeSeq += 1;
  const mod = await import(`../branchOptions?probe=${probeSeq}`);
  return mod.useBranchOptions as BranchOptionsStore;
}

test('empty storage: the store opens on the defaults and writes nothing until a patch', async () => {
  // 干净进程里什么也没落过盘，初值必须是整包默认，且此刻绝不能写盘——一旦初值
  // 计算顺带落一次盘，空窗启动就会留下一条「全是默认值」的伪用户痕迹。
  const patch = await sealedStore(null);
  assert.deepEqual(patch.getState().options, DEFAULT_BRANCH_OPTIONS);
  assert.equal(window.localStorage.getItem(KEY), null);
});

test('patch updates the state and persists the whole package', async () => {
  const patch = await sealedStore(null);
  patch.getState().patch({ showTags: false });
  assert.equal(patch.getState().options.showTags, false);
  // 落盘的是整包，读回要等价（spec 4.4 判断 3 的落盘面）。
  const persisted = JSON.parse(window.localStorage.getItem(KEY)!);
  assert.equal(persisted.showTags, false);
});

test('patch merges onto the current options and keeps earlier fields across writes', async () => {
  const patch = await sealedStore(null);
  patch.getState().patch({ showTags: false });
  // 第二次 patch 只翻两个开关：showTags 上次的勾选态不能回落默认。
  patch.getState().patch({ groupByFolder: false, updateFilterOnClick: false });
  assert.deepEqual(patch.getState().options, {
    ...DEFAULT_BRANCH_OPTIONS,
    showTags: false,
    groupByFolder: false,
    updateFilterOnClick: false,
  });
  // 整包落盘：成熟字段（clickBehavior: 'filter' 默认）也必须按当前态写全。
  assert.deepEqual(JSON.parse(window.localStorage.getItem(KEY)!), {
    ...DEFAULT_BRANCH_OPTIONS,
    showTags: false,
    groupByFolder: false,
    updateFilterOnClick: false,
  });
});

test('a corrupted stored package cannot take the pane down: per-field fallback to default', async () => {
  // 初值之路必须 fresh import 亲走：直调 lib 的 normalize 会让「store 的读盘一行
  // 根本不归一化」的退化照样绿灯。clickBehavior 是两值字面量联合，'teleport' 是
  // 损坏值而非缺键——不能 ?? 了事；三个布尔同理，类型损坏（字符串/数字/null）也要
  // 回默认，不能只拦 null/undefined。四字段一勺烩，断言落地的正是 store 的 options。
  const jack = JSON.stringify({
    clickBehavior: 'teleport',
    showTags: 'yes',
    groupByFolder: null,
    updateFilterOnClick: 0,
  } as unknown);
  const store = await sealedStore(jack);
  assert.deepEqual(store.getState().options, DEFAULT_BRANCH_OPTIONS);
});

test('patch normalizes garbage before it reaches state and storage: corrupt input, clean booleans out', async () => {
  // 控制者裁定 2026-12-15（布尔只收布尔）：`??` 只拦 null/undefined，类型损坏的值会
  // 穿过 normalize 落进类型化状态、再被每次 patch 的 re-normalize 自我增殖。所以
  // patch 收到垃圾（'yes' / null）必须整字段回默认，落到 state 与落盘的都是纯布尔。
  const patch = await sealedStore(null);
  patch.getState().patch({ showTags: 'yes', groupByFolder: null } as never);
  assert.deepEqual(patch.getState().options, DEFAULT_BRANCH_OPTIONS);
  assert.deepEqual(JSON.parse(window.localStorage.getItem(KEY)!), DEFAULT_BRANCH_OPTIONS);
});

test('detached read-only: patch refuses outright — neither the state nor the store moves', async () => {
  // 行为断言。`readOnly` 是 store 自己的字段，`patch` 读的是 `get().readOnly`，
  // 所以 detached 这条路在 harness 里**跑得出来**：直接把该位置真即可（曾按
  // windowRole 缓存判定时才跑不出，那时才需要退化成读源断言）。storage.ts:40 在
  // detached 里 return 掉所有写入，但那道门只保证"没改坏主窗口的整包"；让菜单
  // 当场打勾、重启全没是 Review Focus 4 禁止的失败形状，所以 store 门前再断一次。
  const patch = await sealedStore(null);
  patch.setState({ readOnly: true });
  patch.getState().patch({ showTags: false });
  // 状态不动：detached 里连"当场生效"都不该发生。
  assert.equal(patch.getState().options.showTags, DEFAULT_BRANCH_OPTIONS.showTags);
  // 一次写入都没发出去。
  assert.equal(window.localStorage.getItem(KEY), null);
});

test('detached read-only: the early return sits before any writeJson in the source', () => {
  // 接线契约（补行为断言之所不能）：上面的用例证明"今天不写"，这条钉"写不成的
  // 结构性理由"——早退必须在任何 writeJson 之前。拿早退语句之前的源文断言，比断言
  // 整文件里 writeJson 的总数更贴身：日后有人在 readOnly 判定之前插入一次落盘，
  // 行为用例照样绿（因为最终没写），但这个形状已经错了。
  const src = fs.readFileSync(path.resolve(import.meta.dirname, '../branchOptions.ts'), 'utf8');
  const guard = src.indexOf('if (get().readOnly) return;');
  assert.ok(guard >= 0, 'patch never early-returns on readOnly');
  assert.equal(src.slice(0, guard).includes('writeJson('), false, 'a writeJson sits before the readOnly early return');
});
