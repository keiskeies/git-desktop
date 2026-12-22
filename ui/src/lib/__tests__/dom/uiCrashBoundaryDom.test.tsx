/**
 * DOM behaviour suite: UiCrashBoundary (the render-phase half of the crash story).
 *
 * The incident: a render-phase throw with no boundary anywhere unmounted #root and
 * left a blank WebView2. The two claims that make that impossible again, proven on a
 * real jsdom + real React 18 createRoot (an error boundary's fallback CANNOT be
 * proven through react-dom/server — the server renderer rethrows instead of
 * rendering the fallback, which is why this suite is a DOM suite):
 * - a child that throws during render swaps the region to the recovery card
 *   (title / "repository is safe" line / reload + copy buttons), while a healthy
 *   child still renders through the boundary with no wrapper element of its own;
 * - exactly ONE report reaches the uiCrash sink, with kind 'render', the thrown
 *   message and React's component stack merged in — the component stack is the half
 *   the blank-screen incident lost, and `reports.length === 1` is the claim that the
 *   boundary reports from componentDidCatch once, not from every retry pass.
 *
 * The copy-diagnostics button is clicked for real: the clipboard stub proves the
 * blob a user would paste at support contains the kind line, the message and the
 * component stack — the same three facts the sink got.
 *
 * Expected strings come from the catalogs the component consumes (`failure_en`),
 * never hard-coded prose. App.tsx is not mounted (the fixture's known gap); the
 * boundary is mounted directly, which is exactly what each App.tsx wrap does.
 */
import '../../../__tests__/domFixture';
import test from 'node:test';
import assert from 'node:assert/strict';
import { createElement, type ReactElement } from 'react';
import * as fx from '../../../__tests__/domFixture';

type CrashReport = import('../../../lib/uiCrash').UiCrashReport;

/** Loads the boundary + its reporting module AFTER the fixture installed jsdom. */
async function loadCrashModules() {
  await fx.app(); // guarantees i18n init + the jsdom install, same instance app code sees
  const [uiCrash, boundary, failureEn] = await Promise.all([
    import('../../../lib/uiCrash'),
    import('../../../components/error/UiCrashBoundary'),
    import('../../../i18n/locales/failure'),
  ]);
  return { uiCrash, boundary, failureEn: failureEn.failure_en };
}

/** A component whose only job is to throw during render, like the incident did. */
function makeBomb(message: string): () => ReactElement {
  return function Bomb(): ReactElement {
    throw new Error(message);
  };
}

/** antd wraps every label in a span, so buttons are found through their text. */
function buttonWithText(container: HTMLElement, text: string): HTMLElement | undefined {
  return Array.from(container.querySelectorAll('button')).find((button) =>
    (button.textContent ?? '').includes(text),
  );
}

/**
 * Runs `body` with console.error silenced and restored. React deliberately logs a
 * boundary-caught error plus its component stack to console.error — expected noise
 * here (the SINK is the channel under test), and swallowing it keeps the runner's
 * output about this file's assertions instead of a fake stack trace per test.
 */
async function withoutConsoleError<T>(body: () => Promise<T>): Promise<T> {
  const original = console.error;
  console.error = () => undefined;
  try {
    return await body();
  } finally {
    console.error = original;
  }
}

test('a render throw swaps the region to the recovery card and reports once', async () => {
  const { uiCrash, boundary, failureEn } = await loadCrashModules();
  const reports: CrashReport[] = [];
  uiCrash.setUiCrashSink((report) => void reports.push(report));
  try {
    const message = 'boundary-dom boom (render phase)';
    const mounted = await withoutConsoleError(async () => {
      const Bomb = makeBomb(message);
      return fx.mountUi(createElement(boundary.UiCrashBoundary, null, createElement(Bomb)));
    });
    try {
      // The fallback card: role=alert, with the three claims and both verbs.
      assert.equal(fx.queryAll('alert').length, 1);
      assert.ok(fx.byText(failureEn.crashTitle).length >= 1);
      assert.ok(fx.byText(failureEn.crashSafe).length >= 1);
      assert.ok(buttonWithText(mounted.container, failureEn.crashReload));
      assert.ok(buttonWithText(mounted.container, failureEn.crashCopy));

      // Exactly one report — the boundary reports from componentDidCatch, once.
      assert.equal(reports.length, 1);
      assert.equal(reports[0].kind, 'render');
      assert.equal(reports[0].message, message);
      // The component stack is merged in: this is what names the crashing component
      // after the tree itself is gone — the fact the blank-screen incident lost.
      assert.ok(reports[0].stack.includes('Bomb'));
      assert.match(reports[0].at, /^\d{4}-\d{2}-\d{2}T/);
    } finally {
      mounted.unmount();
    }
  } finally {
    uiCrash.setUiCrashSink(null);
  }
});

test('the overlay variant raises the card to a window layer and the plain variant does not', async () => {
  const { uiCrash, boundary } = await loadCrashModules();
  uiCrash.setUiCrashSink(() => undefined);
  try {
    const mounted = await withoutConsoleError(async () => {
      const Bomb = makeBomb('boundary-dom boom (overlay variant)');
      // Children ride inside the props object because this fixture mounts two
      // siblings (keys are needed); App.tsx uses JSX, where children are implicit.
      return fx.mountUi(
        createElement('div', null, [
          createElement(boundary.UiCrashBoundary, { key: 'plain', children: createElement(Bomb) }),
          createElement(boundary.UiCrashBoundary, {
            key: 'overlay',
            overlay: true,
            children: createElement(Bomb),
          }),
        ]),
      );
    });
    try {
      const cards = Array.from(mounted.container.querySelectorAll<HTMLElement>('.ag-open-error'));
      assert.equal(cards.length, 2);
      // The App.tsx dialog-host/welcome wraps need the layer; a content-region wrap
      // must NOT take it, or a crashed pane would paint a scrim over the healthy
      // header and status bar it is supposed to leave alive.
      assert.equal(cards[0].classList.contains('ag-crash-overlay'), false);
      assert.equal(cards[1].classList.contains('ag-crash-overlay'), true);
    } finally {
      mounted.unmount();
    }
  } finally {
    uiCrash.setUiCrashSink(null);
  }
});

test('healthy children render through the boundary with no report and no wrapper', async () => {
  const { uiCrash, boundary } = await loadCrashModules();
  const seen: CrashReport[] = [];
  uiCrash.setUiCrashSink((report) => void seen.push(report));
  try {
    const mounted = await fx.mountUi(
      createElement(boundary.UiCrashBoundary, null, createElement('p', null, 'healthy region')),
    );
    try {
      assert.equal(mounted.container.querySelector('p')?.textContent, 'healthy region');
      // A boundary without an error must be invisible to the DOM: App.tsx hangs these
      // wraps on CSS-grid rows, and a stray wrapper div would change every layout.
      assert.equal(mounted.container.querySelector('[role="alert"]'), null);
      assert.equal(mounted.container.querySelectorAll('.ag-open-error').length, 0);
      assert.equal(seen.length, 0);
    } finally {
      mounted.unmount();
    }
  } finally {
    uiCrash.setUiCrashSink(null);
  }
});

test('copy-diagnostics puts kind, message and component stack on the clipboard', async () => {
  const { uiCrash, boundary, failureEn } = await loadCrashModules();
  uiCrash.setUiCrashSink(() => undefined);
  const written: string[] = [];
  // `copyText` reads the BARE `navigator` global. The fixture tries to mirror
  // jsdom's navigator onto globalThis, but jsdom defines it as a prototype
  // accessor, the mirror loop skips getter descriptors, and Node >= 21 ships its
  // own `navigator` global without a `clipboard` — so the bare global is Node's
  // object here. Stub `clipboard` on THAT object (own property shadows
  // everything; Node's navigator has no clipboard to restore).
  const nav = globalThis.navigator as unknown as Record<string, unknown>;
  Object.defineProperty(nav, 'clipboard', {
    value: { writeText: (text: string) => void written.push(text) },
    configurable: true,
  });
  try {
    const message = 'boundary-dom boom (copy path)';
    const mounted = await withoutConsoleError(async () => {
      const Bomb = makeBomb(message);
      return fx.mountUi(createElement(boundary.UiCrashBoundary, null, createElement(Bomb)));
    });
    try {
      const copyButton = buttonWithText(mounted.container, failureEn.crashCopy);
      assert.ok(copyButton, 'the crash card offers copy-diagnostics');
      await fx.click(copyButton!);
      assert.equal(written.length, 1);
      // The blob a user pastes at support carries the same three facts the sink got.
      assert.ok(written[0].startsWith('[ui-crash] render @ '));
      assert.ok(written[0].includes(message));
      assert.ok(written[0].includes('Bomb'));
      assert.ok(fx.byText(failureEn.crashCopied).length >= 1);
    } finally {
      mounted.unmount();
    }
  } finally {
    delete nav.clipboard;
    uiCrash.setUiCrashSink(null);
  }
});
