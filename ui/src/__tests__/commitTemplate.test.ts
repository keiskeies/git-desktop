/**
 * Contract guards for the ✎ 提交模板 affordance (DESIGN.md 2.2).
 *
 * These assert against the real catalog through i18next rather than against keys,
 * because the failure this lane can actually ship is a key/parameter mismatch: a
 * tooltip that renders `{{bytes}}` or a raw `commit.templateTooLarge` is invisible to
 * `tsc` and to check-i18n (which proves the key exists, not that the params named in
 * the call match the placeholders in the copy).
 *
 * Also pinned, in order of how each would mislead a user:
 * 1. Every refusal says why, and no refusal collapses into another (D32 / D52③).
 * 2. `not_configured` and an unloaded answer hide the control — a pencil that
 *    inserts nothing is a control without effect (2.13.1).
 * 3. The over-budget sentence quotes the budget the engine sent, never a number this
 *    file invents (D31; AGENT-RULES §5 "魔数必须有出处").
 * 4. Insertion preserves the surrounding text and the caret, including the
 *    `selectionStart === -1` case an unfocused textarea reports.
 */
import '../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { availableLanguages, changeLanguage, i18n } from '../i18n/index';
import { insertAtCaret, templateAffordance } from '../lib/commitTemplate';
import type { CommitTemplate } from '../api/types';

const t = (key: string, options?: Record<string, unknown>) => String(i18n.t(key, options));

async function english() {
  await changeLanguage('en-US');
}

test('commitTemplate: no answer and not_configured both hide the control', async () => {
  await english();
  assert.deepEqual(templateAffordance(null, t, 'en-US'), { kind: 'hidden' });
  assert.deepEqual(templateAffordance({ type: 'not_configured' }, t, 'en-US'), { kind: 'hidden' });
});

test('commitTemplate: a usable template inserts and names its layer and file', async () => {
  await english();
  const answer: CommitTemplate = { type: 'ready', text: 'Fix: \n\n', path: 'C:/git/fix-template.txt', scope: 'global' };
  const result = templateAffordance(answer, t, 'en-US');
  assert.equal(result.kind, 'ready');
  assert.ok(result.kind === 'ready');
  assert.equal(result.text, 'Fix: \n\n');
  // Both halves of the provenance resolve: the layer word comes from the shared
  // config-scope vocabulary, not from a template-local copy of it.
  assert.match(result.hint, /From your global config/);
  assert.match(result.hint, /C:\/git\/fix-template\.txt/);
  assert.ok(!/\{\{|\}\}/.test(result.hint), 'no unresolved interpolation placeholder');
});

test('commitTemplate: an unattributable layer drops the clause instead of naming a wrong one', async () => {
  await english();
  const result = templateAffordance({ type: 'ready', text: 'x', path: '~/tpl.txt' }, t, 'en-US');
  assert.ok(result.kind === 'ready');
  assert.match(result.hint, /~\/tpl\.txt/);
  assert.ok(!/repository|global|system|worktree|command/i.test(result.hint));
});

test('commitTemplate: an empty template is refused, not inserted as nothing', async () => {
  await english();
  const result = templateAffordance({ type: 'ready', text: '', path: 'docs/empty.txt', scope: 'local' }, t, 'en-US');
  assert.ok(result.kind === 'disabled');
  assert.match(result.hint, /empty/i);
  assert.match(result.hint, /docs\/empty\.txt/);
});

test('commitTemplate: every refusal state gets its own sentence, naming the file', async () => {
  await english();
  const cases: { answer: CommitTemplate; reason: RegExp; file: string }[] = [
    { answer: { type: 'broken', path: 'a.txt', problem: { type: 'unreadable' } }, reason: /could not be read/, file: 'a.txt' },
    { answer: { type: 'broken', path: 'b.txt', problem: { type: 'not_text' } }, reason: /not text/, file: 'b.txt' },
    { answer: { type: 'not_trusted', path: 'c.txt', scope: 'local' }, reason: /restricted/i, file: 'c.txt' },
  ];
  const hints = cases.map(({ answer }) => {
    const result = templateAffordance(answer, t, 'en-US');
    assert.ok(result.kind === 'disabled');
    assert.ok(!/\{\{|\}\}/.test(result.hint), `copy fully resolved: ${result.hint}`);
    return result.hint;
  });
  for (const [index, { reason, file }] of cases.entries()) {
    assert.match(hints[index], reason);
    assert.match(hints[index], new RegExp(file.replace('.', '\\.')));
  }
  // Three different reasons, so three different sentences: collapsing them is the
  // D47 "one generic refusal covers everything" regression.
  assert.equal(new Set(hints).size, hints.length);
});

test('commitTemplate: the over-budget sentence quotes the engine budget, not a local constant', async () => {
  await english();
  const answer: CommitTemplate = {
    type: 'broken',
    path: 'big.md',
    problem: { type: 'too_large', bytes: 2_000_000, maxBytes: 1_048_576 },
  };
  const result = templateAffordance(answer, t, 'en-US');
  assert.ok(result.kind === 'disabled');
  // Byte counts go through Intl with the active locale, so the numbers are readable
  // in the user's units rather than as raw counts.
  assert.match(result.hint, /2,000,000|1\.9\s?MiB/);
  assert.match(result.hint, /1,048,576|1\s?MiB/);
  assert.match(result.hint, /big\.md/);

  // Change the budget the engine reports and the sentence changes with it — proof the
  // number is read from the wire instead of a second constant living in this file.
  const doubled = templateAffordance(
    { type: 'broken', path: 'big.md', problem: { type: 'too_large', bytes: 9_000_000, maxBytes: 8_388_608 } },
    t,
    'en-US',
  );
  assert.ok(doubled.kind === 'disabled');
  assert.notEqual(doubled.hint, result.hint);
  assert.match(doubled.hint, /8,388,608|8\s?MiB/);
});

test('commitTemplate: every state resolves in both locales', async () => {
  const answers: CommitTemplate[] = [
    { type: 'ready', text: 'x', path: 'p.txt', scope: 'worktree' },
    { type: 'ready', text: '', path: 'p.txt', scope: 'system' },
    { type: 'broken', path: 'p.txt', problem: { type: 'unreadable' } },
    { type: 'broken', path: 'p.txt', problem: { type: 'not_text' } },
    { type: 'broken', path: 'p.txt', problem: { type: 'too_large', bytes: 4096, maxBytes: 1024 } },
    { type: 'not_trusted', path: 'p.txt', scope: 'command' },
  ];
  for (const language of availableLanguages) {
    await changeLanguage(language);
    for (const answer of answers) {
      const result = templateAffordance(answer, t, language);
      assert.notEqual(result.kind, 'hidden', `${language} ${answer.type} must be shown`);
      assert.ok(result.kind !== 'hidden');
      // A missing key renders the key itself (documented i18next fallback) and a
      // missing param leaves its braces: either one is a visible bug, so neither may
      // survive here.
      assert.ok(
        !/^commit\.|^common\.|scope[A-Z]|\{\{/.test(result.hint),
        `${language} unresolved copy: ${result.hint}`,
      );
    }
  }
  await english();
});

test('insertAtCaret: splices over the selection and returns the caret after the text', () => {
  assert.deepEqual(insertAtCaret('abc', 0, 0, 'X'), { value: 'Xabc', caret: 1 });
  assert.deepEqual(insertAtCaret('abc', 3, 3, 'X'), { value: 'abcX', caret: 4 });
  assert.deepEqual(insertAtCaret('abc', 1, 2, 'X'), { value: 'aXc', caret: 2 });
  // Multi-line prefill keeps its own line structure untouched, and the caret lands
  // after every inserted character (13 = 'Subject\n\nBody'.length).
  assert.deepEqual(insertAtCaret('', 0, 0, 'Subject\n\nBody'), { value: 'Subject\n\nBody', caret: 13 });
});

test('insertAtCaret: survives the offsets an unfocused textarea reports', () => {
  // selectionStart/End are -1 with no selection; naive slicing would prepend from the
  // end of the string instead of the start.
  assert.deepEqual(insertAtCaret('abc', -1, -1, 'X'), { value: 'Xabc', caret: 1 });
  // Out-of-range offsets clamp to the text rather than producing a negative index.
  assert.deepEqual(insertAtCaret('abc', 99, 99, 'X'), { value: 'abcX', caret: 4 });
  // A reversed range cannot delete backwards.
  assert.deepEqual(insertAtCaret('abc', 2, 1, 'X'), { value: 'abXc', caret: 3 });
});
