import test from 'node:test';
import assert from 'node:assert/strict';

import {
  NAV_HISTORY_LIMIT,
  dropRepo,
  dropTab,
  emptyNav,
  pushHistory,
  stepBack,
  stepForward,
  type NavStack,
} from '../diffNav';

interface Identity {
  repoId: string;
  path: string;
}

/** Push a bare path of `repo`, mirroring how the store records a visit. */
function visit<I extends Identity>(stack: NavStack<I>, repoId: string, path: string): NavStack<I> {
  const identity = { repoId, path } as unknown as I;
  return pushHistory(stack, { key: `${repoId}:${path}`, repoId, identity });
}

/** The key under the cursor, or '∅' when the stack is empty. */
function at(stack: NavStack<Identity>): string {
  return stack.entries[stack.cursor]?.key ?? '∅';
}

function keys(stack: NavStack<Identity>): string[] {
  return stack.entries.map((entry) => entry.key);
}

/** Narrow a step result: a null here is a failed expectation, not a code path. */
function must<T>(value: T | null): T {
  if (value === null) throw new Error('expected a step target, got null');
  return value;
}

const EMPTY = emptyNav<Identity>();

test('空栈：后退/前进都返回 null，游标为 -1', () => {
  assert.equal(EMPTY.entries.length, 0);
  assert.equal(EMPTY.cursor, -1);
  assert.equal(stepBack(EMPTY), null);
  assert.equal(stepForward(EMPTY), null);
});

test('单条：既无后退也无前进', () => {
  const one = visit(EMPTY, 'r1', 'a.ts');
  assert.deepEqual(keys(one), ['r1:a.ts']);
  assert.equal(one.cursor, 0);
  assert.equal(at(one), 'r1:a.ts');
  assert.equal(stepBack(one), null);
  assert.equal(stepForward(one), null);
});

test('连续同一身份去重：重复访问不新建条目', () => {
  let stack = visit(EMPTY, 'r1', 'a.ts');
  stack = visit(stack, 'r1', 'b.ts');
  stack = visit(stack, 'r1', 'b.ts');
  assert.deepEqual(keys(stack), ['r1:a.ts', 'r1:b.ts']);
  assert.equal(stack.cursor, 1);
  // 游标处是 b，退回 a 之后再访问 a：与游标同键，仍不新建。
  const back = must(stepBack(stack));
  const landed: NavStack<Identity> = { entries: stack.entries, cursor: back.index };
  assert.deepEqual(keys(pushHistory(landed, stack.entries[back.index])), [
    'r1:a.ts',
    'r1:b.ts',
  ]);
  // 来回折返不算重复：a → b → a 保留三条。
  const roundTrip = visit(visit(visit(EMPTY, 'r1', 'a.ts'), 'r1', 'b.ts'), 'r1', 'a.ts');
  assert.deepEqual(keys(roundTrip), ['r1:a.ts', 'r1:b.ts', 'r1:a.ts']);
});

test('后退一步后新开：重做尾巴被截断，前进清空', () => {
  let stack = visit(visit(visit(EMPTY, 'r1', 'a.ts'), 'r1', 'b.ts'), 'r1', 'c.ts');
  const back = must(stepBack(stack));
  assert.equal(back.entry.key, 'r1:b.ts');
  stack = { entries: stack.entries, cursor: back.index };
  stack = visit(stack, 'r1', 'd.ts');
  assert.deepEqual(keys(stack), ['r1:a.ts', 'r1:b.ts', 'r1:d.ts']);
  assert.equal(stepForward(stack), null);
  const again = stepBack(stack);
  assert.ok(again !== null && again.entry.key === 'r1:b.ts');
});

test('越界：游标夹到合法区间，游标即栈顶时前进为 null', () => {
  const stack = visit(visit(EMPTY, 'r1', 'a.ts'), 'r1', 'b.ts');
  // 游标在栈顶（index 1）→ 无前进；index 0 → 无后退。
  assert.equal(stepForward(stack, 1), null);
  assert.equal(stepBack(stack, 0), null);
  // 陈旧游标（-99 / 99）夹到 [-1, len-1]，不抛异常。
  assert.equal(stepBack(stack, -99), null);
  assert.equal(stepForward(stack, -1)?.entry.key, 'r1:a.ts');
  const fromFuture = must(stepBack(stack, 99));
  // 99 夹到栈顶 1，后退一步即索引 0 的 a。
  assert.equal(fromFuture.index, 0);
  assert.equal(fromFuture.entry.key, 'r1:a.ts');
});

test('上限：超出 NAV_HISTORY_LIMIT 时最旧条目先淘汰，游标停在新访问', () => {
  let stack = EMPTY;
  for (let i = 0; i <= NAV_HISTORY_LIMIT; i += 1) {
    stack = visit(stack, 'r1', `f${i}.ts`);
  }
  assert.equal(stack.entries.length, NAV_HISTORY_LIMIT);
  assert.equal(stack.cursor, NAV_HISTORY_LIMIT - 1);
  assert.equal(at(stack), `r1:f${NAV_HISTORY_LIMIT}.ts`);
  assert.equal(keys(stack)[0], 'r1:f1.ts');
  assert.equal(stepForward(stack), null);
});

test('关闭当前条目：移除后游标落到补位的邻居', () => {
  let stack = visit(visit(visit(EMPTY, 'r1', 'a.ts'), 'r1', 'b.ts'), 'r1', 'c.ts');
  stack = dropTab(stack, 'r1:b.ts');
  assert.deepEqual(keys(stack), ['r1:a.ts', 'r1:c.ts']);
  // 原游标 1 处条目死去，补进该槽位的是 c（索引 1）。
  assert.equal(stack.cursor, 1);
  assert.equal(at(stack), 'r1:c.ts');
  const back = stepBack(stack);
  assert.ok(back !== null && back.entry.key === 'r1:a.ts');
});

test('关闭中间条目：其前方的游标左移，后退目标不被关闭的条目挡住', () => {
  let stack = visit(
    visit(visit(visit(EMPTY, 'r1', 'a.ts'), 'r1', 'b.ts'), 'r1', 'c.ts'),
    'r1',
    'd.ts',
  );
  // 用户此刻正看 b（游标 1，重做尾巴 c、d 还在）。
  stack = { entries: stack.entries, cursor: 1 };
  // 关闭前方的 c（重做尾巴里的一条）：不影响游标位置。
  const beforeCursorGone = dropTab(stack, 'r1:c.ts');
  assert.deepEqual(keys(beforeCursorGone), ['r1:a.ts', 'r1:b.ts', 'r1:d.ts']);
  assert.equal(beforeCursorGone.cursor, 1);
  // 关闭更早的 a：游标左移一位，仍停在 b。
  const olderGone = dropTab(stack, 'r1:a.ts');
  assert.deepEqual(keys(olderGone), ['r1:b.ts', 'r1:c.ts', 'r1:d.ts']);
  assert.equal(olderGone.cursor, 0);
  assert.equal(at(olderGone), 'r1:b.ts');
  assert.equal(stepBack(olderGone), null);
});

test('关闭唯一条目：栈清空、游标回 -1，按钮全禁用', () => {
  const stack = visit(EMPTY, 'r1', 'a.ts');
  const emptied = dropTab(stack, 'r1:a.ts');
  assert.deepEqual(keys(emptied), []);
  assert.equal(emptied.cursor, -1);
  assert.equal(stepBack(emptied), null);
  assert.equal(stepForward(emptied), null);
});

test('dropRepo：整仓条目清除，多仓游标修复', () => {
  let stack = visit(
    visit(visit(visit(EMPTY, 'r1', 'a.ts'), 'r2', 'x.ts'), 'r1', 'b.ts'),
    'r2',
    'y.ts',
  );
  // 游标在 r2:y（索引 3）。关掉 r1 的 a、b 两条 → 游标左移两位到 r2:y（索引 1）。
  stack = dropRepo(stack, 'r1');
  assert.deepEqual(keys(stack), ['r2:x.ts', 'r2:y.ts']);
  assert.equal(stack.cursor, 1);
  assert.equal(at(stack), 'r2:y.ts');
  assert.equal(stepBack(stack)?.entry.key, 'r2:x.ts');
  // 关掉当前所在的整仓：只剩另一仓的条目，游标夹到末尾。
  const onlyOther = dropRepo(visit(EMPTY, 'r2', 'x.ts'), 'r2');
  assert.equal(onlyOther.cursor, -1);
  // 没有命中任何条目时原栈原样返回（引用相等，供 store 跳过无谓 set）。
  assert.equal(dropRepo(stack, 'r9'), stack);
  assert.equal(dropTab(stack, 'r2:z.ts'), stack);
});

test('键相同即身份相同：不同对象、同 key 视为同一条目', () => {
  const first = pushHistory(EMPTY, { key: 'k', repoId: 'r1', identity: { repoId: 'r1', path: 'a' } });
  const second = pushHistory(first, { key: 'k', repoId: 'r1', identity: { repoId: 'r1', path: 'a' } });
  assert.equal(second, first);
  assert.equal(second.entries.length, 1);
});
