/**
 * Unit tests for the enablement rules in `lib/editCommands.ts` — the layer that
 * turns the engine's answers (DESIGN.md 2.12.1 「按选区与剪贴板状态启停」) into the
 * six menu booleans.
 *
 * The engine answers fed to `editAvailability` here are NOT invented: each row's
 * `queryCommandEnabled` stub mirrors measurements taken on the shipped engine
 * family (Chromium 158) for this task — see .tmp/lanec-editmenu/engine-probe.log
 * and the clean-page replay .tmp/lanec-editmenu/replay-probe.log (UA recorded in
 * both). What these tests pin is the APP's composition on top of those answers:
 * which engine answers pass through, which are gated, and why.
 *
 * One deliberate finding pinned below: the comment at editCommands.ts:126 claims
 * "empty input: ... selectAll enabled", but the engine (EXP1, trusted click focus
 * AND script focus) answers selectAll FALSE for an empty input. The tests pin the
 * MEASURED answer (false) and flag the comment; editCommands.ts is read-only for
 * this lane, so the comment discrepancy is reported, not edited.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  editAvailability,
  insertClipboardText,
  probePaste,
  runEditCommand,
  type ClipboardBridge,
  type EditAvailability,
  type EditTarget,
} from '../lib/editCommands';

type EngineAnswers = Partial<Record<'undo' | 'redo' | 'cut' | 'copy' | 'selectAll', boolean>>;

const doc = globalThis.document as unknown as {
  queryCommandEnabled?: (command: string) => boolean;
  execCommand?: (...args: unknown[]) => boolean;
};

/** Install the engine stub for one test; remove it after (harness owns `document`). */
function withEngine(answers: EngineAnswers, run: () => void): void {
  doc.queryCommandEnabled = (command) => answers[command as keyof EngineAnswers] === true;
  try {
    run();
  } finally {
    delete doc.queryCommandEnabled;
  }
}

const target = (flags: { read_only?: boolean; masked?: boolean }): EditTarget => ({
  // The availability rules never touch `element`; the DOM classes do not exist in
  // the Node harness (harness.mjs), and `editTargetOf`/`closestEditable` — the one
  // part of editCommands.ts that needs real Element/HTMLInputElement — is
  // therefore not unit-testable here and is reported as a known gap.
  element: {} as unknown as HTMLInputElement,
  read_only: flags.read_only === true,
  masked: flags.masked === true,
});

/** The six booleans in spec order, as one projection — one assertion per row. */
const vector = (a: EditAvailability): (boolean | null)[] => [a.undo, a.redo, a.cut, a.copy, a.paste, a.selectAll];

test('matrix: every target shape maps its measured engine answers through the app gates', () => {
  // Row shape: [name, engine stub (from engine-probe.log), target flags, pasteAvailable, expected].
  const rows: [string, EngineAnswers, { read_only?: boolean; masked?: boolean }, boolean, boolean[]][] = [
    // EXP1 (trusted click focus, empty, no history): engine all false. Paste off:
    // probe says the clipboard is empty. Every row dead => the menu itself is
    // suppressed downstream (buildEditMenu returns [], D39⑨).
    ['empty', {}, {}, false, [false, false, false, false, false, false]],
    // empty-value + clipboard has text: Paste is the ONLY row that lives, and it
    // lives on the probe's word alone — the engine answered false to everything.
    ['empty-value', {}, {}, true, [false, false, false, false, true, false]],
    // Engine answers cut/copy/selectAll TRUE while the script-visible selection
    // API sees NONE — measured on type=email, the one input where that is provable
    // (replay-probe.log R-EMAIL: trusted Ctrl+A on "a@b.c" => sel [null,null] yet
    // cut/copy/selectAll true and execCommand('copy') succeeds; the engine holds a
    // selection the API cannot see, editCommands.ts:134-141). The app forwards.
    ['no-selection', { cut: true, copy: true, selectAll: true }, {}, true, [false, false, true, true, true, true]],
    // R-SEL (normal input, trusted Ctrl+A on typed "abc"): undo true (typing
    // history) + cut/copy/selectAll true with an expanded selection
    // (replay-probe.log).
    ['selection', { undo: true, cut: true, copy: true, selectAll: true }, {}, true, [true, false, true, true, true, true]],
    // EXP3+EXP5 readonly WITH selection: the engine answers undo TRUE (document
    // stack — EXP5 rewrote another field from here) and cut FALSE / copy TRUE.
    // The app gate kills undo/redo (never undo another field from a read-only
    // one), kills paste (nothing may be typed), and lets copy/selectAll through
    // — copy has NO app-side read_only conjunct on purpose (editCommands.ts:163).
    [
      'readonly+selection',
      { undo: true, copy: true, selectAll: true },
      { read_only: true },
      true,
      [false, false, false, true, false, true],
    ],
    // EXP4 password WITH selection (trusted typing "secret" + trusted Ctrl+A):
    // engine cut/copy stay FALSE even with text highlighted (EXP4: execCommand
    // lied "true" but the value stayed intact); undo true (history), selectAll
    // true. 「密码框不提供 Copy」 is inherited from the engine, not re-implemented.
    ['masked+selection', { undo: true, selectAll: true }, { masked: true }, true, [true, false, false, false, true, true]],
    // EXP3 readonly, value present, NO selection: engine copy is FALSE here —
    // read-only does not guarantee Copy, selection does. The contrast with
    // readonly+selection above is the point of this row.
    ['content-without-selection', { selectAll: true }, { read_only: true }, true, [false, false, false, false, false, true]],
  ];
  for (const [name, engine, flags, pasteAvailable, expected] of rows) {
    withEngine(engine, () => {
      assert.deepEqual(vector(editAvailability(target(flags), pasteAvailable)), expected, `row "${name}"`);
    });
  }
});

test('masked field: copy rides the engine answer verbatim (no app-side override either way)', () => {
  // The masked row above proves copy=false when the engine says false. The other
  // direction matters just as much for "inherited, not duplicated": if the engine
  // ever answers true (a future engine, a non-masked reuse of the target), the
  // app must NOT have added a masked conjunct that silently overrides it.
  withEngine({ copy: true }, () => {
    assert.equal(editAvailability(target({ masked: true }), false).copy, true);
  });
});

test('undo/redo on a read-only field are gated even though the engine says yes', () => {
  // EXP5 measured: readonly-focused `queryCommandEnabled('undo') === true` and
  // executing it rewrote the OTHER field. The engine fact is documented at
  // editCommands.ts:143-148; this pins the app's deliberate discretion.
  withEngine({ undo: true, redo: true }, () => {
    const a = editAvailability(target({ read_only: true }), true);
    assert.equal(a.undo, false);
    assert.equal(a.redo, false);
    // Same engine answers on an editable field pass through untouched.
    const b = editAvailability(target({}), true);
    assert.equal(b.undo, true);
    assert.equal(b.redo, true);
  });
});

test('a throwing queryCommandEnabled degrades to false, never to a crash', () => {
  const previous = doc.queryCommandEnabled;
  doc.queryCommandEnabled = () => {
    throw new Error('engine unavailable');
  };
  try {
    const a = editAvailability(target({}), true);
    assert.deepEqual(vector(a), [false, false, false, false, true, false]);
  } finally {
    if (previous) doc.queryCommandEnabled = previous;
    else delete doc.queryCommandEnabled;
  }
});

interface BridgeSpec {
  native: boolean;
  hasText?: () => Promise<boolean>;
}

function bridgeOf(spec: BridgeSpec): ClipboardBridge {
  return { native: spec.native, hasText: spec.hasText ?? (async () => true), read: async () => 'clipboard text' };
}

/** Install a fake `navigator.permissions` (Node's native navigator has none). */
async function withPermissions(
  query: ((name: unknown) => Promise<{ state: string }>) | null,
  run: (calls: { query: number }) => Promise<void>,
): Promise<void> {
  const nav = globalThis.navigator as unknown as { permissions?: { query: (d: unknown) => Promise<{ state: string }> } };
  const calls = { query: 0 };
  nav.permissions = {
    query: async (name: unknown) => {
      calls.query += 1;
      if (!query) throw new Error('no permissions API');
      return query(name);
    },
  };
  try {
    await run(calls);
  } finally {
    delete nav.permissions;
  }
}

test('probePaste, native shell: permission state is never consulted', async () => {
  // Opening the menu must not raise a web permission prompt (editCommands.ts:193-205,
  // D39⑥: a right-click that pops a modal is a product violation).
  await withPermissions(async () => ({ state: 'granted' }), async (calls) => {
    assert.deepEqual(await probePaste(bridgeOf({ native: true })), { enabled: true });
    assert.equal(calls.query, 0);
    assert.deepEqual(await probePaste(bridgeOf({ native: true, hasText: async () => false })), {
      enabled: false,
      reason: 'empty',
    });
  });
});

test('probePaste, web path: only `granted` reads; prompt/denied/unknown are blocked without reading', async () => {
  await withPermissions(async () => ({ state: 'prompt' }), async (calls) => {
    let read = 0;
    const probe = await probePaste(bridgeOf({ native: false, hasText: async () => { read += 1; return true; } }));
    assert.deepEqual(probe, { enabled: false, reason: 'blocked' });
    assert.equal(calls.query, 1, 'the web path consults the permission exactly once');
    assert.equal(read, 0, 'a prompt-state permission must never be followed by a read (it would block the menu)');
  });
  await withPermissions(async () => ({ state: 'denied' }), async () => {
    assert.deepEqual(await probePaste(bridgeOf({ native: false })), { enabled: false, reason: 'blocked' });
  });
  await withPermissions(null, async () => {
    // No Permissions API to trust => blocked, per editCommands.ts:214-217.
    assert.deepEqual(await probePaste(bridgeOf({ native: false })), { enabled: false, reason: 'blocked' });
  });
  await withPermissions(async () => ({ state: 'granted' }), async () => {
    assert.deepEqual(await probePaste(bridgeOf({ native: false })), { enabled: true });
  });
});

test('probePaste: a clipboard read that throws reports blocked, not a guess', async () => {
  await withPermissions(null, async () => {
    const probe = await probePaste(
      bridgeOf({ native: true, hasText: async () => { throw new Error('shell died mid-read'); } }),
    );
    assert.deepEqual(probe, { enabled: false, reason: 'blocked' });
  });
});

interface FakeElement {
  selectionStart: number | null;
  selectionEnd: number | null;
  focusCalls: unknown[];
  selectionCalls: [number, number][];
  focus(options?: unknown): void;
  setSelectionRange(start: number, end: number): void;
}

function fakeElement(start: number | null, end: number | null): FakeElement {
  return {
    selectionStart: start,
    selectionEnd: end,
    focusCalls: [],
    selectionCalls: [],
    focus(options?: unknown) {
      this.focusCalls.push(options);
    },
    setSelectionRange(s: number, e: number) {
      this.selectionCalls.push([s, e]);
    },
  };
}

function withExecCommand(impl: (...args: unknown[]) => boolean, run: (calls: unknown[][]) => void): void {
  const calls: unknown[][] = [];
  doc.execCommand = (...args: unknown[]) => {
    calls.push(args);
    return impl(...args);
  };
  try {
    run(calls);
  } finally {
    delete doc.execCommand;
  }
}

test('runEditCommand re-focuses and re-applies the selection before issuing', () => {
  const element = fakeElement(2, 5);
  const target2: EditTarget = { element: element as unknown as HTMLInputElement, read_only: false, masked: false };
  withExecCommand(() => true, (calls) => {
    assert.equal(runEditCommand(target2, 'copy'), true);
    assert.deepEqual(element.focusCalls, [{ preventScroll: true }]);
    assert.deepEqual(element.selectionCalls, [[2, 5]]);
    assert.deepEqual(calls, [['copy']]);
  });
});

test('runEditCommand skips setSelectionRange when the engine reports no selection (type=email)', () => {
  // editCommands.ts:134-141: email/number report selectionStart === null by spec;
  // calling setSelectionRange there throws InvalidStateError in the real engine.
  const element = fakeElement(null, null);
  const target2: EditTarget = { element: element as unknown as HTMLInputElement, read_only: false, masked: false };
  withExecCommand(() => true, () => {
    assert.equal(runEditCommand(target2, 'copy'), true);
    assert.deepEqual(element.selectionCalls, []);
    assert.equal(element.focusCalls.length, 1);
  });
});

test('runEditCommand refuses paste from script (measured: engine never supports it)', () => {
  // EXP6: queryCommandSupported('paste') === false on Chromium 158. The caller
  // must go through the clipboard bridge + insertClipboardText instead.
  const element = fakeElement(0, 0);
  const target2: EditTarget = { element: element as unknown as HTMLInputElement, read_only: false, masked: false };
  withExecCommand(() => true, (calls) => {
    assert.equal(runEditCommand(target2, 'paste'), false);
    assert.deepEqual(calls, [], 'paste must never reach execCommand');
  });
});

test('runEditCommand turns a throwing execCommand into false', () => {
  const element = fakeElement(0, 1);
  const target2: EditTarget = { element: element as unknown as HTMLInputElement, read_only: false, masked: false };
  withExecCommand(() => {
    throw new Error('execCommand exploded');
  }, () => {
    assert.equal(runEditCommand(target2, 'cut'), false);
  });
});

test('insertClipboardText goes through insertText so one Undo removes one paste', () => {
  const element = fakeElement(3, 3);
  const target2: EditTarget = { element: element as unknown as HTMLInputElement, read_only: false, masked: false };
  withExecCommand(() => true, (calls) => {
    assert.equal(insertClipboardText(target2, 'hello'), true);
    assert.deepEqual(calls, [['insertText', false, 'hello']]);
    assert.deepEqual(element.focusCalls, [{ preventScroll: true }]);
  });
  withExecCommand(() => {
    throw new Error('no insertText here');
  }, () => {
    assert.equal(insertClipboardText(target2, 'hello'), false);
  });
});
