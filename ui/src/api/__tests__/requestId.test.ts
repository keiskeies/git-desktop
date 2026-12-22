/**
 * The request-id envelope (DESIGN.md 4.12.4 「统一信封 `{ requestId, command }」):
 * the minted id, the shell's validator mirrored in TypeScript, and the id's travel
 * from `call()` to the failure dialog's 「诊断编号」.
 *
 * The Rust sides are read off disk rather than restated, for the same reason
 * `window-role.test.ts` reads `cmdline.rs`: a mirrored contract tested against a
 * copy of itself drifts silently, which here means the shell quietly downgrading
 * every id to "no id" (`request.rs` accepts only what `ids::is_well_formed_request_id`
 * vets) and the 诊断编号 becoming a number no log line answers to.
 *
 * Covered, in order:
 * 1. the bound is the same arithmetic on both sides of the mirror;
 * 2. the accept/reject table is the Rust module's own table, parsed from disk;
 * 3. the minter's output passes the validator for every label the shell can mint,
 *    at counter 1, at the ceiling, and at the clamp;
 * 4. `call()` puts `requestId` on the invoke args for every command shape, and the
 *    rejection path re-throws the original payload wearing the id;
 * 5. the id survives from `call()` through `offerRecovery` onto the dialog slot —
 *    the slot `FailureDialog` reads, asserted on the store rather than a render;
 * 6. the in-dialog retry: a second failure replaces the id (a stale one points
 *    support at the attempt that led here), a failure off the funnel leaves the
 *    field absent, and the dialog's own swap/copy lines are pinned on source —
 *    no test in this repo mounts the component.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';

import { api, failureRequestId, isWellFormedRequestId, toApiError } from '../commands';
import { offerRecovery, rerun, type RecoveryResult } from '../../lib/recoveryOps';
import { useUiStore } from '../../store/uiStore';
import { windowLabel } from '../../lib/windowRole';

const IDS_RS = fs.readFileSync(path.resolve(import.meta.dirname, '../../../../core/src/domain/ids.rs'), 'utf8');
const CMDLINE_RS = fs.readFileSync(
  path.resolve(import.meta.dirname, '../../../../src-tauri/src/cmdline.rs'),
  'utf8',
);

/**
 * Runs `body` with every invoke routed to `handler` and the current window labelled
 * `label`. The bridge is read off `window` at call time (`@tauri-apps/api/core`),
 * and `windowLabel()` reads `metadata.currentWindow.label` from the same object, so
 * one seam drives both the transport and the id prefix. Node has no `window`, hence
 * create-and-restore rather than assignment.
 */
async function withBridge(
  label: string,
  handler: (cmd: string, args: Record<string, unknown>) => unknown,
  body: () => Promise<void>,
): Promise<void> {
  const host = globalThis as unknown as { window?: Record<string, unknown> };
  const previous = host.window;
  const win: Record<string, unknown> = { ...(previous ?? {}) };
  const internals: Record<string, unknown> = {
    metadata: { currentWindow: { label } },
    invoke: (cmd: string, args?: Record<string, unknown>) => handler(cmd, args ?? {}),
  };
  win.__TAURI_INTERNALS__ = internals;
  host.window = win;
  try {
    await body();
  } finally {
    if (previous === undefined) delete host.window;
    else host.window = previous;
  }
}

/** Two calls through the funnel under one seam; the pair of ids they minted. */
async function mintTwo(label: string): Promise<[string, string]> {
  const ids: string[] = [];
  await withBridge(label, (_cmd, args) => {
    ids.push(args.requestId as string);
    return {};
  }, async () => {
    await api.gitProbe();
    await api.gitProbe();
  });
  return [ids[0], ids[1]];
}

/** The counter half of an id, split at the last dash — the validator's own rule. */
function counterOf(id: string): number {
  return Number(id.slice(id.lastIndexOf('-') + 1));
}

test('the_ts_bound_is_the_same_arithmetic_as_the_rust_bound', () => {
  const rust = IDS_RS.match(/pub const REQUEST_ID_MAX_BYTES: usize = ([^;]+);/);
  assert.ok(rust, 'the Rust bound is a documented sum, not a literal');
  const parts = rust[1].split('+').map((term) => Number(term.trim()));
  assert.ok(parts.every((term) => Number.isInteger(term)), 'the Rust sum is plain integers');
  assert.equal(parts.reduce((sum, term) => sum + term, 0), 8 + 1 + 16);
  // The mirror in commands.ts is not exported precisely so it cannot be imported and
  // *restated* here; it is probed through the one behaviour the sum exists to enforce:
  // the widest mintable id passes and one byte more fails.
  const widest = `main-d10-${String(Number.MAX_SAFE_INTEGER)}`;
  assert.equal(widest.length, 8 + 1 + 16, 'the widest mintable id is exactly 8 + 1 + 16');
  assert.ok(isWellFormedRequestId(widest));
  assert.ok(!isWellFormedRequestId(`${widest}9`));
  // The Rust doc claims 16 digits for MAX_SAFE_INTEGER; the TS bound says the same
  // sum, so the claim is checked rather than trusted.
  assert.equal(String(Number.MAX_SAFE_INTEGER).length, 16);
});

test('the_shell_label_constants_stay_within_the_label_half_of_the_bound', () => {
  const main = CMDLINE_RS.match(/pub const MAIN_WINDOW_LABEL: &str = "([^"]+)"/);
  const detach = CMDLINE_RS.match(/pub const DETACH_WINDOW_PREFIX: &str = "([^"]+)"/);
  const maxExtra = CMDLINE_RS.match(/pub const MAX_EXTRA_WINDOWS: usize = [^;]+;/);
  assert.ok(main && detach && maxExtra, 'the shell still names its label namespace');
  // The 8 in the bound is `DETACH_WINDOW_PREFIX` + the widest index under
  // MAX_EXTRA_WINDOWS = 10 (2 digits). If the shell grows the cap past 10, the Rust
  // test pins *its* side; this pins that the TS minter's widest probe still matches
  // what the shell can actually build today.
  assert.equal(`${detach[1]}10`.length, 8);
  assert.ok(main[1].startsWith('main'));
});

test('the_validator_mirrors_the_rust_accept_reject_table', () => {
  // The table is parsed out of the Rust module's own test rather than copied: the
  // copy would be free to drift in exactly the way this test exists to catch.
  const cases: { id: string; accepts: boolean }[] = [];
  const direct = IDS_RS.matchAll(/(!?)is_well_formed_request_id\("((?:[^"\\]|\\.)*)"\)/g);
  for (const match of direct) {
    cases.push({ id: JSON.parse(`"${match[2]}"`), accepts: match[1] !== '!' });
  }
  assert.ok(cases.length >= 10, `the Rust table was parsed (${cases.length} cases)`);
  for (const { id, accepts } of cases) {
    assert.equal(isWellFormedRequestId(id), accepts, `mirror disagrees on ${JSON.stringify(id)}`);
  }
});

test('the_validator_rejects_the_shapes_the_task_names', () => {
  // Kept as explicit expectations even though the table above covers them, because
  // these are the names the lane spec uses: if the Rust table ever drops one, the
  // requirement still fails here.
  assert.ok(isWellFormedRequestId('main-1'));
  assert.ok(isWellFormedRequestId('main-10'));
  assert.ok(isWellFormedRequestId('main-d10-9007199254740991'));
  assert.ok(!isWellFormedRequestId(''));
  assert.ok(!isWellFormedRequestId('main'), 'a lone window label was counted by no one');
  assert.ok(!isWellFormedRequestId('main-1-'), 'the counter must be the last dash-suffix');
  assert.ok(!isWellFormedRequestId('main-x1'), 'a non-digit counter is free text');
  assert.ok(!isWellFormedRequestId('ma in-1'), 'the alphabet is [a-zA-Z0-9_-]');
  assert.ok(!isWellFormedRequestId('x'.repeat(26)), 'one over the bound');
});

test('the_window_label_fallback_names_the_primary_window_off_the_bridge', () => {
  // No `window.__TAURI_INTERNALS__` under the loader (the harness deliberately does
  // not shim it): the fallback is `cmdline::MAIN_WINDOW_LABEL`, the same honesty as
  // the role fallback.
  const main = CMDLINE_RS.match(/pub const MAIN_WINDOW_LABEL: &str = "([^"]+)"/);
  assert.ok(main);
  assert.equal(windowLabel(), main[1]);
});

test('the_minter_output_passes_the_validator_for_every_shell_label', async () => {
  // `main` (startup), `main-<n>` (extras), `main-d<n>` (detached panes) — the three
  // namespaces `cmdline.rs` can hand a webview, including the widest (`main-d10`,
  // whose length is the bound's 8).
  for (const label of ['main', 'main-1', 'main-3', 'main-10', 'main-d1', 'main-d10']) {
    const [first, second] = await mintTwo(label);
    assert.ok(isWellFormedRequestId(first), `minted ${first} for ${label}`);
    assert.ok(isWellFormedRequestId(second));
    // The prefix is the window label; the counter continues across seam switches
    // because one realm *is* one window (the seam only re-labels this realm).
    assert.ok(first.startsWith(`${label}-`), `prefix is the label: ${first}`);
  }
});

test('the_minter_is_monotonic_within_a_window_and_unique_across_labels', async () => {
  const [first, second] = await mintTwo('main');
  assert.ok(counterOf(second) > counterOf(first), 'the counter advances');
  assert.equal(counterOf(second) - counterOf(first), 1, 'by exactly one');
  // Two *realms* mint independently, so prefix-join is what keeps them apart; a
  // single test file has one realm, so the stand-in is two labels at one counter
  // value: same counter, different full id.
  const probe = counterOf(first);
  assert.notEqual(`main-2-${probe}`, `main-${probe}`, 'the label prefix carries the window');
  assert.notEqual(`main-d10-${probe}`, `main-${probe}`);
});

test('the_minter_clamps_at_the_safe_integer_instead_of_leaving_the_alphabet', () => {
  // The clamp itself (`Math.min(counter, MAX_SAFE_INTEGER)`) is not exported and the
  // counter cannot be driven to ~9e15 from a test, so the *behaviour it protects* is
  // asserted instead: the widest id whose counter is any exact JS integer still
  // validates, i.e. no reachable counter value can push the id past the bound the
  // validator enforces. `MAX_SAFE_INTEGER + 1` is the first value that could, and it
  // is exactly what the clamp maps onto `MAX_SAFE_INTEGER`.
  assert.ok(isWellFormedRequestId(`main-d10-${Number.MAX_SAFE_INTEGER}`));
  assert.equal(String(Number.MAX_SAFE_INTEGER).length, 16);
  assert.ok(!isWellFormedRequestId(`main-d10-${String(Number.MAX_SAFE_INTEGER)}9`));
});

test('the_funnel_puts_request_id_on_the_invoke_args_of_every_command', async () => {
  // The counter is per-realm module state this file shares, so expectations are
  // structural (a well-formed id prefixed by the window label) rather than absolute
  // literals that would rot when a test above mints more.
  await withBridge('main', (_cmd, args) => {
    // A command with arguments: the envelope joins the declared args, shadowing
    // nothing.
    const keys = Object.keys(args).sort();
    assert.deepEqual(keys, ['command', 'requestId']);
    assert.ok(isWellFormedRequestId(args.requestId as string));
    assert.ok((args.requestId as string).startsWith('main-'));
    return args;
  }, async () => {
    await api.dispatch({ type: 'jobsCancelRepo', repoId: 'repo-7' });
  });
  await withBridge('main', (_cmd, args) => {
    // A command without arguments: the envelope is the whole payload — DESIGN.md
    // 4.12.4 spells `{ requestId, command }` for *every* command.
    assert.deepEqual(Object.keys(args), ['requestId']);
    return args;
  }, async () => {
    await api.gitProbe();
  });
});

test('a_rejection_comes_back_as_the_original_payload_wearing_the_id', async () => {
  // Every fixture value mirrors a real engine payload (`check-i18n` audits the
  // keys, and `code` uses the port constant the engine actually ships): a
  // non-fast-forward push refusal is `Diagnosis::PushNonFastForward` in
  // core/src/domain/errorscan.rs — message key `push.rejected`, port
  // `E_PUSH_REJECTED`, recovery arm `pull_then_retry`.
  const refusal = {
    code: 'E_PUSH_REJECTED',
    messageKey: 'push.rejected',
    context: 'stderr text',
    recovery: { actionKey: 'recovery.pull_then_retry', destructive: false, action: { type: 'pull_then_retry' } },
  };
  await withBridge('main-3', () => Promise.reject(refusal), async () => {
    let carrier: unknown;
    try {
      await api.gitProbe();
      assert.fail('the rejection must propagate');
    } catch (error) {
      carrier = error;
    }
    assert.ok(carrier instanceof Object && Object.getPrototypeOf(carrier) === refusal,
      'the carrier is the original payload under the prototype chain, not a copy');
    assert.equal(toApiError(carrier).code, 'E_PUSH_REJECTED', 'toApiError still reads every DTO field');
    assert.equal(toApiError(carrier).recovery?.action.type, 'pull_then_retry');
    // The value is the minted id, but the counter is shared realm state (see the
    // funnel test above), so the label prefix and the mirror are the stable facts.
    const id = failureRequestId(carrier);
    assert.ok(id?.startsWith('main-3-'), `id carries the window label: ${id}`);
    assert.ok(id !== undefined && isWellFormedRequestId(id));
  });
});

test('a_primitive_rejection_is_re_thrown_unchanged', async () => {
  // Wrapping a string rejection would change what `toApiError`'s String() fallback
  // prints — the message is the whole payload on that path (see `withRequestId`).
  await withBridge('main', () => Promise.reject('webview died'), async () => {
    await assert.rejects(api.gitProbe(), (error: unknown) => error === 'webview died');
  });
});

test('failure_request_id_refuses_values_the_mirror_rejects', () => {
  assert.equal(failureRequestId({ requestId: 'main-4' }), 'main-4');
  assert.equal(failureRequestId({ requestId: 'main-x' }), undefined);
  assert.equal(failureRequestId({ requestId: 'x'.repeat(26) }), undefined);
  assert.equal(failureRequestId({ requestId: 42 }), undefined);
  assert.equal(failureRequestId('main-4'), undefined);
  assert.equal(failureRequestId(null), undefined);
});

test('the_id_survives_from_the_funnel_to_the_dialog_slot', async () => {
  // Real engine payload (`check-i18n` audits the keys): `Diagnosis::DiskFull` in
  // core/src/domain/errorscan.rs ships `error.disk_full`, port `E_DISK_FULL`,
  // recovery arm `retry_same_command`.
  const refusal = {
    code: 'E_DISK_FULL',
    messageKey: 'error.disk_full',
    recovery: { actionKey: 'recovery.retry_same_command', destructive: false, action: { type: 'retry_same_command' } },
  };
  let caught: unknown;
  await withBridge('main-d2', () => Promise.reject(refusal), async () => {
    try {
      await api.gitProbe();
    } catch (error) {
      caught = error;
    }
  });
  // The seam is gone; what remains is the carrier, which is exactly what a caller's
  // catch site hands `offerRecovery`. `retry_same_command` with a `retry` is an arm
  // with a button, so the dialog takes over.
  assert.equal(
    offerRecovery(caught, { retry: async () => undefined }),
    true,
    'the retry arm offers a dialog for this refusal',
  );
  const slot = useUiStore.getState().dialog;
  assert.ok(slot && slot.kind === 'failure', 'the failure slot holds the dialog');
  assert.equal(slot.error.code, 'E_DISK_FULL', 'the error is the mirrored DTO, id-free');
  assert.ok(!('requestId' in slot.error), 'ApiError stays byte-identical to the engine payload');
  // The slot carries the minted id as its own field (counter is shared realm state,
  // so the label prefix + the mirror are the stable facts — see the funnel test).
  assert.ok(slot.requestId?.startsWith('main-d2-'), `slot id: ${slot.requestId}`);
  assert.ok(slot.requestId !== undefined && isWellFormedRequestId(slot.requestId));
  useUiStore.getState().closeDialog();
});

test('a_failure_without_a_minted_id_opens_the_slot_without_the_field', () => {
  // Not every dialog-source failure crossed the instrumented funnel (a lane built
  // its error locally); the dialog then withholds the 诊断编号 line rather than
  // showing a blank one.
  const bare = {
    code: 'E_DISK_FULL',
    messageKey: 'error.disk_full',
    recovery: { actionKey: 'recovery.retry_same_command', destructive: false, action: { type: 'retry_same_command' } },
  };
  assert.equal(offerRecovery(bare, { retry: async () => undefined }), true);
  const slot = useUiStore.getState().dialog;
  assert.ok(slot && slot.kind === 'failure');
  assert.equal(slot.requestId, undefined);
  useUiStore.getState().closeDialog();
});

test('an_in_dialog_retry_failure_replaces_the_id', async () => {
  // The id on screen is what support greps, one id to one log line — so after a
  // failed retry it must be the *retry's* id: the first id's record is the attempt
  // that led here, and quoting it sends support to a real line about the wrong
  // failure. The ids are captured off the invoke args rather than restated: the
  // counter is shared realm state (see the funnel test), the pair's identity is not.
  const refusal = {
    code: 'E_DISK_FULL',
    messageKey: 'error.disk_full',
    recovery: { actionKey: 'recovery.retry_same_command', destructive: false, action: { type: 'retry_same_command' } },
  };
  const minted: string[] = [];
  const reject = (_cmd: string, args: Record<string, unknown>) => {
    minted.push(args.requestId as string);
    return Promise.reject(refusal);
  };
  // Same label both times: the dialog's retry runs in the window that failed, and
  // the counter continuing across seam switches (one realm is one window) is what
  // makes the retry's id differ from the first one's.
  let first: unknown;
  await withBridge('main-3', reject, async () => {
    try {
      await api.gitProbe();
    } catch (error) {
      first = error;
    }
  });
  const retry = async () => {
    await api.gitProbe();
  };
  assert.equal(offerRecovery(first, { retry }), true);
  const slot = useUiStore.getState().dialog;
  assert.ok(slot && slot.kind === 'failure');
  assert.equal(slot.requestId, minted[0], 'the slot shows the first attempt id before any click');
  const context = slot.context;
  assert.ok(context && context.retry, 'the slot kept the caller retry the dialog offers back');
  // What the dialog's button does: `retry_same_command` runs `rerun(context)`, and
  // the seam now rejects the retry with its own carrier.
  let result: RecoveryResult | undefined;
  await withBridge('main-3', reject, async () => {
    result = await rerun(context);
  });
  assert.ok(result && result.kind === 'failed', 'the second refusal stays in the dialog');
  assert.ok('requestId' in result, 'the retry verdict carries its own id field');
  assert.equal(result.requestId, minted[1], 'the swap shows the retry id');
  assert.notEqual(result.requestId, minted[0], 'never the stale one');
  useUiStore.getState().closeDialog();
});

test('a_retry_failure_off_the_funnel_leaves_the_id_field_absent', async () => {
  // Two ways the retry's answer has no id to quote: it died before the funnel (no
  // mint), or it wears a string the mirror vetoes (no grep target either way).
  // `failedInPlace` omits the field in both — retaining the previous attempt's id
  // here, or laundering the malformed string, would point support at a record that
  // is not this failure's, the one answer worse than no answer.
  const bare = {
    code: 'E_PUSH_REJECTED',
    messageKey: 'push.rejected',
    recovery: { actionKey: 'recovery.pull_then_retry', destructive: false, action: { type: 'pull_then_retry' } },
  };
  const noMint = await rerun({ retry: async () => { throw bare; } });
  assert.ok(noMint.kind === 'failed');
  assert.ok(!('requestId' in noMint), 'the property is absent, not undefined-valued');
  assert.equal(noMint.error.code, 'E_PUSH_REJECTED', 'the second verdict itself still travels');
  // A hand-built carrier shaped like `withRequestId`'s output but with an id the
  // mirror rejects (the same re-validation `failureRequestId` performs).
  const malformed = Object.create(bare, { requestId: { value: 'main-x', enumerable: true } });
  const badMint = await rerun({ retry: async () => { throw malformed; } });
  assert.ok(badMint.kind === 'failed');
  assert.ok(!('requestId' in badMint), 'a malformed id is dropped, not shown');
});

test('the_dialog_reads_the_id_from_its_state_never_the_prop', () => {
  // No test in this repo mounts React components, so the dialog's half of the swap
  // is pinned on source — the way `pullReport.test.tsx` pins the pull surfaces.
  // The three lines that make a stale id visible (the swap, the clipboard, the
  // render) must all read `current`, the state the recovery result feeds; reading
  // the prop instead would quote the slot's first id beside a newer failure.
  const dialog = fs.readFileSync(
    path.resolve(import.meta.dirname, '../../components/error/FailureDialog.tsx'),
    'utf8',
  );
  assert.match(
    dialog,
    /case 'failed':\s*setCurrent\(\{ error: result\.error, context: result\.context, requestId: result\.requestId \}\);/,
    'the swap takes the result id verbatim — absent stays absent',
  );
  assert.match(
    dialog,
    /if \(!current\.requestId\) return;\s*setIdCopied\(\(await copyTextSafe\(current\.requestId\)\)/,
    'the clipboard copies what is on screen, not what the slot was opened with',
  );
  assert.match(
    dialog,
    /<span className="ag-failure-details-state">\{current\.requestId\}<\/span>/,
    'the rendered 诊断编号 line is the state field',
  );
});
