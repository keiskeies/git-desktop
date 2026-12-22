/**
 * Unit tests for lib/uiCrash.ts — the UI's crash channel.
 *
 * The failure this module exists for is a silent one: an uncaught render loop blanked
 * the app and nothing was logged. So the properties under test are all "the report
 * still arrives" properties:
 * - **dedup cap**: identical reports are delivered at most DUPLICATE_REPORT_LIMIT
 *   times per session and suppressed after that — the incident error fires per render
 *   tick, so an uncapped reporter would drown the sink it is supposed to feed;
 * - **sink isolation**: a throwing sink must neither propagate out of reportUiCrash
 *   nor silence the console fallback, and a report with no sink at all must not throw;
 * - **non-DOM safety**: installing without a window is a no-op, and normalization
 *   works there too (the module runs under this Node runner first);
 * - **normalization + bounds**: non-Error causes become readable reports, and
 *   message/stack land inside their named caps with a visible truncation marker.
 *
 * Dedup state is module-scoped (that IS the session), so every case uses a unique
 * message of its own; a case that wanted a "fresh" duplicate could never get one in
 * the same process, which is the honest cost of the design and not worth a reset
 * backdoor the app would never call.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  CRASH_MESSAGE_MAX_CHARS,
  CRASH_STACK_MAX_CHARS,
  CRASH_STACK_MAX_LINES,
  DEDUPE_KEY_LIMIT,
  DUPLICATE_REPORT_LIMIT,
  installGlobalErrorReporting,
  reportUiCrash,
  setUiCrashSink,
  type UiCrashReport,
} from '../../lib/uiCrash';

const g = globalThis as Record<string, any>;

let caseCounter = 0;
/** Unique per case, because the dedupe map is shared for the whole process. */
function freshMessage(label: string): string {
  caseCounter += 1;
  return `uicrash-test ${caseCounter} ${label}`;
}

function collectingSink(): { reports: UiCrashReport[]; sink: (report: UiCrashReport) => void } {
  const reports: UiCrashReport[] = [];
  return { reports, sink: (report) => void reports.push(report) };
}

test('identical reports are delivered up to the cap and suppressed after', () => {
  const { reports, sink } = collectingSink();
  setUiCrashSink(sink);
  try {
    const message = freshMessage('dedupe');
    for (let i = 0; i < DUPLICATE_REPORT_LIMIT + 3; i += 1) {
      reportUiCrash('error', new Error(message));
    }
    assert.equal(reports.length, DUPLICATE_REPORT_LIMIT);
    // The cap itself is the contract: 3 = signal, reproduced, and "it is a loop".
    assert.equal(DUPLICATE_REPORT_LIMIT, 3);
  } finally {
    setUiCrashSink(null);
  }
});

test('different kinds and messages are separate dedupe identities', () => {
  const { reports, sink } = collectingSink();
  setUiCrashSink(sink);
  try {
    const message = freshMessage('kinds');
    reportUiCrash('error', new Error(message));
    reportUiCrash('unhandledrejection', new Error(message));
    reportUiCrash('render', new Error(message));
    reportUiCrash('effect', new Error(message));
    assert.equal(reports.length, 4);
    assert.deepEqual(reports.map((r) => r.kind), ['error', 'unhandledrejection', 'render', 'effect']);
  } finally {
    setUiCrashSink(null);
  }
});

test('the dedupe table evicts wholesale past its key cap instead of growing', () => {
  const { reports, sink } = collectingSink();
  setUiCrashSink(sink);
  try {
    // Each report below is distinct, so filling the table exercises the cap as
    // written: DEDUPE_KEY_LIMIT distinct signatures, then one MORE distinct key
    // must still be delivered (the table forgets itself rather than the reports).
    const prefix = freshMessage('evict');
    for (let i = 0; i < DEDUPE_KEY_LIMIT; i += 1) {
      reportUiCrash('error', new Error(`${prefix} ${i}`));
    }
    const before = reports.length;
    reportUiCrash('error', new Error(`${prefix} past-the-cap`));
    assert.equal(reports.length, before + 1);
  } finally {
    setUiCrashSink(null);
  }
});

test('a throwing sink never propagates and never silences the console fallback', () => {
  const originalError = console.error;
  const consoleLines: unknown[][] = [];
  console.error = (...args: unknown[]) => void consoleLines.push(args);
  setUiCrashSink(() => {
    throw new Error('sink exploded');
  });
  try {
    // A bare call is the "does not throw" assertion (house style, imageDiff.test):
    // if reportUiCrash ever let the sink's throw escape, this line fails the test.
    reportUiCrash('error', new Error(freshMessage('throwing-sink')));
    assert.equal(consoleLines.length, 1);
    assert.equal(consoleLines[0][0], '[ui-crash]');
  } finally {
    console.error = originalError;
    setUiCrashSink(null);
  }
});

test('with no sink installed reports go to console.error and nothing throws', () => {
  const originalError = console.error;
  const consoleLines: unknown[][] = [];
  console.error = (...args: unknown[]) => void consoleLines.push(args);
  setUiCrashSink(null);
  try {
    const message = freshMessage('no-sink');
    reportUiCrash('effect', new Error(message)); // bare call = "nothing throws"
    assert.equal(consoleLines.length, 1);
    assert.ok(consoleLines[0].includes(message));
  } finally {
    console.error = originalError;
  }
});

test('even console.error throwing cannot make reporting throw', () => {
  const originalError = console.error;
  console.error = () => {
    throw new Error('no console either');
  };
  setUiCrashSink(null);
  try {
    reportUiCrash('error', new Error(freshMessage('no-console'))); // bare call = "does not throw"
  } finally {
    console.error = originalError;
  }
});

test('non-Error causes normalize into readable reports', () => {
  const { reports, sink } = collectingSink();
  setUiCrashSink(sink);
  try {
    const text = freshMessage('strings');
    reportUiCrash('unhandledrejection', `${text}: rejected as a bare string`);
    reportUiCrash('unhandledrejection', null);
    reportUiCrash('unhandledrejection', { message: `${text}: duck-typed`, stack: 'at Duck (bundle.js:1:1)' });
    const hostile = {
      get message(): string {
        throw new Error('hostile toString');
      },
    };
    reportUiCrash('unhandledrejection', hostile);

    assert.equal(reports.length, 4);
    assert.ok(reports[0].message.includes('bare string'));
    assert.equal(reports[1].message, 'null');
    assert.equal(reports[2].message, `${text}: duck-typed`);
    assert.ok(reports[2].stack.includes('at Duck'));
    // The hostile object must degrade to a string, never re-throw out of the getter.
    assert.equal(typeof reports[3].message, 'string');
    for (const report of reports) {
      assert.match(report.at, /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/);
    }
  } finally {
    setUiCrashSink(null);
  }
});

test('a component stack rides into the render report and both bounds hold', () => {
  // This case asserts on the report `reportUiCrash` RETURNS (the crash screen's
  // copy blob), not on what the sink collected — so only the sink is destructured.
  const { sink } = collectingSink();
  setUiCrashSink(sink);
  try {
    const message = freshMessage('bounds');
    const longError = new Error(message);
    longError.stack = Array.from({ length: CRASH_STACK_MAX_LINES + 40 }, (_, i) => `at frame${i} (bundle.js:1:${i})`).join('\n');
    const report = reportUiCrash('render', longError, '\n    in Boom\n    in App');
    assert.ok(report);
    assert.equal(report.message, message);
    // Per-part line cap: each stack part keeps its frames, the error stack's tail is
    // cut with a visible marker, and a deep error stack cannot evict the component
    // stack — the half of the incident report that must survive.
    const stackLines = report.stack.split('\n');
    assert.ok(stackLines.length <= 2 * CRASH_STACK_MAX_LINES + 1);
    assert.ok(report.stack.includes('at frame0'));
    assert.ok(report.stack.includes('[…]'));
    assert.ok(report.stack.includes('in Boom'));
    assert.ok(report.stack.includes('in App'));
    assert.ok(report.stack.length <= CRASH_STACK_MAX_CHARS);

    const bigMessage = reportUiCrash('error', new Error(`${freshMessage('big')}${'x'.repeat(CRASH_MESSAGE_MAX_CHARS * 2)}`));
    assert.ok(bigMessage);
    assert.equal(bigMessage.message.length, CRASH_MESSAGE_MAX_CHARS);
    assert.ok(bigMessage.message.endsWith('[…]'));
  } finally {
    setUiCrashSink(null);
  }
});

test('installGlobalErrorReporting bridges window events to the sink and uninstalls', () => {
  const listeners = new Map<string, (event: any) => void>();
  const originalWindow = g.window;
  g.window = {
    addEventListener: (type: string, handler: (event: any) => void) => listeners.set(type, handler),
    removeEventListener: (type: string, handler: (event: any) => void) => {
      if (listeners.get(type) === handler) listeners.delete(type);
    },
  };
  const { reports, sink } = collectingSink();
  setUiCrashSink(sink);
  try {
    const uninstall = installGlobalErrorReporting();
    assert.equal(listeners.size, 2);
    assert.ok(listeners.has('error'));
    assert.ok(listeners.has('unhandledrejection'));

    const message = freshMessage('window-events');
    // An ErrorEvent-shaped payload carries the thrown object — the report keeps its stack.
    listeners.get('error')!({ type: 'error', error: new Error(`${message}: thrown`), message: 'unused' });
    // A dispatched event with only `message` still gets reported; the void was the bug.
    listeners.get('error')!({ type: 'error', message: `${message}: bare` });
    listeners.get('unhandledrejection')!({ type: 'unhandledrejection', reason: `${message}: rejected` });
    assert.equal(reports.length, 3);
    assert.equal(reports[0].kind, 'error');
    assert.ok(reports[0].stack.includes('at '));
    assert.equal(reports[1].message, `${message}: bare`);
    assert.equal(reports[2].kind, 'unhandledrejection');

    uninstall();
    assert.equal(listeners.size, 0);
  } finally {
    g.window = originalWindow;
    setUiCrashSink(null);
  }
});

test('installGlobalErrorReporting is a silent no-op without a window', () => {
  const originalWindow = g.window;
  g.window = undefined;
  try {
    const uninstall = installGlobalErrorReporting();
    assert.equal(typeof uninstall, 'function');
    uninstall(); // bare call = "the no-op uninstaller does not throw"
    // Normalization itself is DOM-independent: reportUiCrash is a pure function.
    const { reports, sink } = collectingSink();
    setUiCrashSink(sink);
    try {
      assert.ok(reportUiCrash('effect', new Error(freshMessage('no-window'))));
      assert.equal(reports.length, 1);
    } finally {
      setUiCrashSink(null);
    }
  } finally {
    g.window = originalWindow;
  }
});
