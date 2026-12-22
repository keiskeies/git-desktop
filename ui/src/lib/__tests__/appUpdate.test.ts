/**
 * Unit tests for the self-update decision module (DESIGN.md 4.11).
 *
 * Each assertion names the real change that would make it fail — a comment here
 * is a contract line, not decoration: when the engine, the DTO, or the product
 * decision moves, the failing test should say *which* of the three moved.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import {
  autoCountdownSecs,
  decideNotice,
  decidePanelProjection,
  installable,
  progressOf,
  startupCheckDue,
} from '../appUpdate';
import type { UpdateProgressDto, UpdateStatusDto } from '../../api/types';

/** A provisioned, automatic, in-app installation that has never been asked. */
function status(overrides: Partial<UpdateStatusDto> = {}): UpdateStatusDto {
  return {
    currentVersion: '1.2.3',
    delivery: 'in_app',
    channel: 'stable',
    check: 'automatic',
    checked: false,
    offered: false,
    ...overrides,
  };
}

const TAURI = { tauri: true };

test('startup trigger fires only under the automatic policy', () => {
  // Fails if the trigger ever calls home under manual_only (the middle policy
  // exists precisely so nothing phones home unattended) or under disabled.
  assert.equal(startupCheckDue({ settingsLoaded: true, check: 'automatic' }), true);
  assert.equal(startupCheckDue({ settingsLoaded: true, check: 'manual_only' }), false);
  assert.equal(startupCheckDue({ settingsLoaded: true, check: 'disabled' }), false);
  // Fails if an unloaded settings document — where the policy is *unknown*, not
  // automatic — starts authorising network calls.
  assert.equal(startupCheckDue({ settingsLoaded: false, check: 'automatic' }), false);
});

test('a build without an update channel shows no settings fault', () => {
  // Fails if the panel starts rendering a disabled 「检查更新」 under
  // not_provisioned (DTO api/types.ts:3049 forbids implying a setting is off).
  const projection = decidePanelProjection(status({ delivery: 'not_provisioned' }), TAURI);
  assert.equal(projection?.kind, 'not-provisioned');
  assert.equal(projection?.canCheck, false);
  // Fails if the honest explanation key stops being quoted from the engine.
  assert.equal(projection?.heldKey, 'update.delivery.not_provisioned');
});

test('system-package and unsupported deliveries block even a manual press', () => {
  // Fails if `update_check(manual)` starts succeeding under these deliveries —
  // the Rust side refuses them regardless of `manual`, so a live button would
  // promise a press that can never work.
  for (const delivery of ['system_package', 'platform_unsupported'] as const) {
    const projection = decidePanelProjection(status({ delivery }), TAURI);
    assert.equal(projection?.kind, 'blocked');
    assert.equal(projection?.canCheck, false);
    assert.equal(projection?.heldKey, `update.delivery.${delivery}`);
  }
});

test('never-checked is not an error: live button, no hold, no timestamp invented', () => {
  // Fails if the projection starts treating checked=false as a failure (held) —
  // the engine's fresh status is `checked:false` on every call until a request
  // goes out (update.rs `Lane::status`), which is the normal first-open state.
  const projection = decidePanelProjection(status(), TAURI);
  assert.equal(projection?.kind, 'ready');
  assert.equal(projection?.canCheck, true);
  assert.equal(projection?.heldKey, null);
  // Fails if the projection starts synthesising a "last checked" value the
  // status never provided: the panel may only render the row from `lastAttempt`.
  assert.equal(projection?.offerVersion, null);
  assert.equal(projection?.installVersion, null);
});

test('a throttled automatic path still allows the manual button', () => {
  // Fails if `canCheck` starts consulting the throttle clock: a press bypasses
  // it (commands.ts updateCheck doc), so greying out beside a countdown would
  // contradict the engine contract.
  const projection = decidePanelProjection(status({ nextCheckInSecs: 3600, held: 'update.hold.throttled' }), TAURI);
  assert.equal(projection?.canCheck, true);
  // The engine's own reason still gets quoted verbatim.
  assert.equal(projection?.heldKey, 'update.hold.throttled');
});

test('the disabled policy disables the button too, and says who chose it', () => {
  // Fails if Rust starts honouring a manual press under policy_disabled — the
  // refusal is deliberate (update_check doc: refusals a press cannot bypass), so
  // the button must not invite a press that returns the same refusal.
  const projection = decidePanelProjection(status({ check: 'disabled', held: 'update.hold.policy_disabled' }), TAURI);
  assert.equal(projection?.canCheck, false);
  assert.equal(projection?.heldKey, 'update.hold.policy_disabled');
});

test('manual_only keeps the button live and hides the countdown', () => {
  // Fails if a countdown renders beside manual_only: `nextCheckInSecs` describes
  // the automatic path only, and under manual_only no automatic check will ever
  // happen, so the row would promise a check that cannot occur.
  const s = status({ check: 'manual_only', nextCheckInSecs: 7200 });
  assert.equal(decidePanelProjection(s, TAURI)?.canCheck, true);
  assert.equal(autoCountdownSecs(s), null);
  // Fails if a *null* or zero countdown starts rendering as "in 0 seconds".
  assert.equal(autoCountdownSecs(status({ nextCheckInSecs: null })), null);
  assert.equal(autoCountdownSecs(status({ nextCheckInSecs: 0 })), null);
  // Fails if the seconds leak through unfiltered on the one path that may show them.
  assert.equal(autoCountdownSecs(status({ nextCheckInSecs: 3600 })), 3600);
});

test('the primary action follows downloadedVersion, never a newer announcement', () => {
  // Fails if the offer starts outranking a verified download: a second endpoint
  // answer landing during verification must not retarget 「安装」 at a build
  // nobody parked on disk (the version-stamped events exist for exactly this).
  const s = status({
    offered: true,
    announcedVersion: '1.3.0',
    downloadedVersion: '1.2.9',
  });
  const projection = decidePanelProjection(s, TAURI);
  assert.equal(projection?.kind, 'downloaded');
  assert.equal(projection?.installVersion, '1.2.9');
  assert.equal(installable(s), true);
  // Fails if `offered` alone ever enables the install button.
  assert.equal(installable(status({ offered: true, announcedVersion: '1.3.0' })), false);
});

test('an offer needs offered, not announcedVersion', () => {
  // Fails if the panel starts keying the download button off announcedVersion:
  // a suppressed announcement (older, prerelease-on-stable, dismissed) must not
  // render as actionable (DTO: "The panel's primary button follows this").
  const projection = decidePanelProjection(
    status({ offered: false, announcedVersion: '1.3.0', suppression: 'update.suppressed.skipped', dismissedVersion: '1.3.0' }),
    TAURI,
  );
  assert.equal(projection?.kind, 'suppressed');
  assert.equal(projection?.offerVersion, null);
  assert.equal(projection?.suppressionKey, 'update.suppressed.skipped');
  // The offered case carries the version for 「下载 x.y.z」.
  const offered = decidePanelProjection(status({ offered: true, announcedVersion: '1.4.0' }), TAURI);
  assert.equal(offered?.kind, 'offer');
  assert.equal(offered?.offerVersion, '1.4.0');
});

test('progress events are honoured only for versions the status tracks', () => {
  const s = status({ offered: true, announcedVersion: '1.3.0', downloading: '1.3.0' });
  // Fails if the version-stamped rule (api/types.ts:3065) is dropped: an event
  // for a superseded build would drive a progress bar nobody announced.
  const stale: UpdateProgressDto = { type: 'progress', version: '1.2.0', downloaded: 10, total: 100 };
  assert.equal(progressOf(s, stale), null);
  const live: UpdateProgressDto = { type: 'progress', version: '1.3.0', downloaded: 50, total: 100 };
  assert.deepEqual(progressOf(s, live), { type: 'downloading', version: '1.3.0', percent: 50 });
  // Fails if a missing total renders 0% — the bar must go indeterminate, not
  // claim nothing arrived.
  const noTotal: UpdateProgressDto = { type: 'started', version: '1.3.0', total: null };
  assert.deepEqual(progressOf(s, noTotal), { type: 'downloading', version: '1.3.0', percent: null });
  // A failure without a version is about the attempt in general and always passes.
  const global: UpdateProgressDto = { type: 'failed', kind: 'transport', retryable: true };
  assert.deepEqual(progressOf(s, global), { type: 'failed', version: null, kind: 'transport', retryable: true });
  // A failure naming another version is as stale as its progress events.
  const staleFail: UpdateProgressDto = { type: 'failed', version: '1.2.0', kind: 'verification', retryable: false };
  assert.equal(progressOf(s, staleFail), null);
  // Installing belongs to the tracked download, not to any version.
  const installing: UpdateProgressDto = { type: 'installing', version: '1.3.0' };
  assert.deepEqual(progressOf(s, installing), { type: 'installing', version: '1.3.0' });
});

test('the notice offers, is version-keyed on dismissal, and never hides a ready install', () => {
  const offered = status({ offered: true, announcedVersion: '1.3.0' });
  assert.deepEqual(decideNotice(offered, null), { kind: 'offer', version: '1.3.0' });
  // Fails if dismissal stops being version-keyed: dismissing 1.3.0 must not
  // silence a later 1.4.0 announcement in the same session.
  assert.equal(decideNotice(offered, '1.3.0'), null);
  assert.deepEqual(decideNotice(offered, '1.2.9'), { kind: 'offer', version: '1.3.0' });
  // Fails if a dismissal ever hides a verified download: 「重启安装」 survives
  // dismissal by product decision — bytes already on disk must stay installable.
  const ready = status({ offered: true, announcedVersion: '1.3.0', downloadedVersion: '1.3.0' });
  assert.deepEqual(decideNotice(ready, '1.3.0'), { kind: 'downloaded', version: '1.3.0' });
  // Fails if the notice shows under a delivery whose actions it cannot honour.
  assert.equal(decideNotice(status({ delivery: 'system_package', offered: true, announcedVersion: '1.3.0' }), null), null);
  // Fails if the notice keys off announcedVersion instead of offered.
  assert.equal(decideNotice(status({ announcedVersion: '1.3.0', offered: false }), null), null);
});

test('without the desktop bridge the panel says so and decides nothing else', () => {
  // Fails if update commands ever stop being desktop-only (commands.ts gates
  // every shell surface on isTauri); the browser preview must show the
  // desktopOnly line and no update fiction.
  const projection = decidePanelProjection(null, { tauri: false });
  assert.equal(projection?.kind, 'desktop-only');
  assert.equal(projection?.canCheck, false);
  // Fails if "status not loaded yet" starts rendering as a decision: null means
  // the panel shows settings fields and fetches once, with no fake projection.
  assert.equal(decidePanelProjection(null, TAURI), null);
});
