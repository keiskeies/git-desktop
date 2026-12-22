/**
 * DOM behaviour suite: ResizeHandle's direction contract (DESIGN.md D213).
 *
 * The incident this pins: the details-pane divider between the changed-files
 * list and the commit message dragged BACKWARDS — dragging it up grew the list
 * downward. The old `invert` prop patched only the pointer path (a sign, not a
 * side), the key handler never read it, and call sites copy-pasted `invert`
 * without checking which side of the handle the sized region sits on. D213
 * replaced it with one geometric declaration, `growsTowards`, that drives the
 * pointer sign AND the arrow keys from a single table. This suite asserts that
 * single source per direction, in the two postures the bug used:
 *
 * - growsTowards 'down' (the details divider: the sized region sits ABOVE the
 *   handle): dragging DOWN and ArrowDown grow.
 * - growsTowards 'up' (the log's row splitter and, since D214, the commit
 *   message box under its top-border handle: the region sits BELOW): dragging
 *   UP and ArrowUp grow — the exact posture `invert` was copied from.
 *
 * Column directions are asserted too ('right'/'left'), plus clamping and the
 * Home/End/Enter keys, because those are the handle's whole observable contract
 * and the suite mounts the component directly — no other test has ever driven
 * a pointer drag through it.
 *
 * jsdom has no layout: what is asserted is the value the handle reports
 * (`aria-valuenow` on a controlled state wrapper — exactly what the app wires
 * to the store), never a pixel. `setPointerCapture` is stubbed on the jsdom
 * Element prototype: the capture is a browser concern, the sign is the claim.
 */
import '../../../__tests__/domFixture';
import test from 'node:test';
import assert from 'node:assert/strict';
import { act, createElement, useState, type ReactElement } from 'react';
import * as fx from '../../../__tests__/domFixture';

type HandleModule = typeof import('../../../components/common/ResizeHandle');
type GrowthDirection = import('../../../components/common/ResizeHandle').GrowthDirection;

/** Load the handle AFTER the fixture installed jsdom (import-order contract). */
async function loadHandle(): Promise<HandleModule> {
  await fx.app();
  return import('../../../components/common/ResizeHandle');
}

/** Stub the capture API jsdom lacks; the drag math never consults it. */
function stubPointerCapture(): void {
  const proto = fx.nativeWindow.Element.prototype as any;
  if (!proto.setPointerCapture) {
    proto.setPointerCapture = () => undefined;
    proto.releasePointerCapture = () => undefined;
  }
}

/**
 * Mount one controlled handle at `start` and return the separator element plus
 * the live value: the readout is the handle's own aria-valuenow, so the
 * assertion travels the same path the store does in the app.
 */
async function mountHandle(
  handle: HandleModule,
  props: { growsTowards: GrowthDirection; start: number; min: number; max: number },
): Promise<{ el: HTMLElement; value: () => number; unmount(): void }> {
  const { ResizeHandle } = handle;
  let latest = props.start;
  function Harness(): ReactElement {
    const [value, setValue] = useState(props.start);
    latest = value;
    return createElement(ResizeHandle, {
      growsTowards: props.growsTowards,
      value,
      min: props.min,
      max: props.max,
      onChange: setValue,
      onReset: () => setValue(props.start),
      label: 'resize-test-handle',
    });
  }
  const mounted = await fx.mountUi(createElement(Harness));
  return {
    el: fx.queryOne('separator', { name: 'resize-test-handle', within: mounted.container }),
    value: () => latest,
    unmount: mounted.unmount,
  };
}

/** Drag gesture: capture at `from`, move to `to` (screen px), release. */
async function drag(el: HTMLElement, from: { x: number; y: number }, to: { x: number; y: number }): Promise<void> {
  const w = fx.nativeWindow as any;
  const fire = (type: string, point: { x: number; y: number }) => {
    el.dispatchEvent(
      new w.PointerEvent(type, { bubbles: true, cancelable: true, button: 0, pointerId: 1, clientX: point.x, clientY: point.y }),
    );
  };
  // One act per gesture: every dispatch drives setState in the harness.
  act(() => {
    fire('pointerdown', from);
    fire('pointermove', to);
    fire('pointerup', to);
  });
  await fx.flush();
}

const START = 140;
const MIN = 84;
const MAX = 480;

test('growsTowards "down": dragging DOWN grows the value (details divider posture)', async () => {
  stubPointerCapture();
  const handle = await loadHandle();
  const h = await mountHandle(handle, { growsTowards: 'down', start: START, min: MIN, max: MAX });
  try {
    // The D212 bug: this handle dragged backwards. A 40px drag DOWN must ADD 40.
    await drag(h.el, { x: 200, y: 300 }, { x: 200, y: 340 });
    assert.equal(h.value(), START + 40);
    assert.equal(Number(h.el.getAttribute('aria-valuenow')), START + 40);
    // And the reverse drag shrinks — the sign is symmetric, not absolute.
    await drag(h.el, { x: 200, y: 340 }, { x: 200, y: 300 });
    assert.equal(h.value(), START);
  } finally {
    h.unmount();
  }
});

test('growsTowards "up": dragging UP grows the value (row-splitter posture)', async () => {
  stubPointerCapture();
  const handle = await loadHandle();
  const h = await mountHandle(handle, { growsTowards: 'up', start: START, min: MIN, max: MAX });
  try {
    await drag(h.el, { x: 200, y: 300 }, { x: 200, y: 260 });
    assert.equal(h.value(), START + 40);
  } finally {
    h.unmount();
  }
});

test('column directions: "right" grows with a right drag, "left" with a left drag', async () => {
  stubPointerCapture();
  const handle = await loadHandle();
  const right = await mountHandle(handle, { growsTowards: 'right', start: START, min: MIN, max: MAX });
  try {
    await drag(right.el, { x: 300, y: 200 }, { x: 330, y: 200 });
    assert.equal(right.value(), START + 30);
  } finally {
    right.unmount();
  }
  const left = await mountHandle(handle, { growsTowards: 'left', start: START, min: MIN, max: MAX });
  try {
    await drag(left.el, { x: 300, y: 200 }, { x: 270, y: 200 });
    assert.equal(left.value(), START + 30);
  } finally {
    left.unmount();
  }
});

test('pointer and keyboard share one sign table (D213): keys follow growsTowards', async () => {
  stubPointerCapture();
  const handle = await loadHandle();
  // The old defect: `invert` never reached the key handler, so a handle could
  // drag correctly and key backwards. Both postures, both arrows, same table.
  const down = await mountHandle(handle, { growsTowards: 'down', start: START, min: MIN, max: MAX });
  try {
    act(() => fx.fireKeyDown(down.el, { key: 'ArrowDown' }));
    await fx.flush();
    assert.equal(down.value(), START + 16, 'ArrowDown grows a "down" handle');
    act(() => fx.fireKeyDown(down.el, { key: 'ArrowUp' }));
    await fx.flush();
    assert.equal(down.value(), START, 'ArrowUp shrinks it back');
  } finally {
    down.unmount();
  }
  const up = await mountHandle(handle, { growsTowards: 'up', start: START, min: MIN, max: MAX });
  try {
    act(() => fx.fireKeyDown(up.el, { key: 'ArrowUp' }));
    await fx.flush();
    assert.equal(up.value(), START + 16, 'ArrowUp grows an "up" handle');
  } finally {
    up.unmount();
  }
});

test('clamps at max/min under drag and answers Home/End/Enter', async () => {
  stubPointerCapture();
  const handle = await loadHandle();
  const h = await mountHandle(handle, { growsTowards: 'down', start: START, min: MIN, max: MAX });
  try {
    await drag(h.el, { x: 0, y: 100 }, { x: 0, y: 5000 });
    assert.equal(h.value(), MAX, 'drag past max clamps');
    act(() => fx.fireKeyDown(h.el, { key: 'Home' }));
    await fx.flush();
    assert.equal(h.value(), MIN);
    act(() => fx.fireKeyDown(h.el, { key: 'End' }));
    await fx.flush();
    assert.equal(h.value(), MAX);
    // Enter and the double-click both reset to the mounted default (START).
    act(() => fx.fireKeyDown(h.el, { key: 'Enter' }));
    await fx.flush();
    assert.equal(h.value(), START);
  } finally {
    h.unmount();
  }
});
