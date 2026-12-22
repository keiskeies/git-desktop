/**
 * Contract tests for the welcome-page Git guidance (DESIGN.md 2.13.2-1
 * 「检测 Git」). Two properties matter commercially:
 *
 * 1. Never cry wolf: a healthy probe (supported/recommended) renders nothing.
 * 2. Never swallow the diagnosis: the engine's error key is the user's only
 *    explanation for a broken probe, so it rides through verbatim, and the
 *    version thresholds come from the DTO — the UI keeps no version literal of
 *    its own (magic-number rule: the single source is core, see the module header).
 *
 * The banner is a key+args record translated at render time (keycapture
 * contract), so these tests assert key identity, never finished copy.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { decideGitGuidance, gitNeedsGuidance, type GitGuidance, type GitProbeLike } from '../lib/gitGuidance';

const PROBE_BASE: GitProbeLike = {
  verdict: 'unsupported',
  version: '2.30.0',
  minimum: '2.20.0',
  recommended: '2.45.0',
};

function need(guidance: GitGuidance | null): GitGuidance {
  assert.notEqual(guidance, null, 'decideGitGuidance was expected to produce a banner for this probe');
  return guidance as GitGuidance;
}

test('supported and recommended verdicts produce no guidance at all — the welcome page must stay silent', () => {
  // A false banner on day one teaches users to ignore the banner. Both
  // healthy verdicts short-circuit, with and without the WSL fields set.
  for (const verdict of ['supported', 'recommended'] as const) {
    const probe: GitProbeLike = { ...PROBE_BASE, verdict };
    assert.equal(gitNeedsGuidance(probe), false, `verdict=${verdict} must not need guidance`);
    assert.equal(decideGitGuidance({ probe, windows: true, wslDistro: 'Ubuntu' }), null, `verdict=${verdict} on Windows with a distro must still stay silent`);
  }
});

test("the engine's git-not-found key is the missing arm; every other error key is probeError with the key passed through verbatim", () => {
  // gitGuidance.ts:27-34: E_GIT_UNAVAILABLE is minted exactly when git could
  // not be spawned. Any other key means git RAN and answered wrongly — telling
  // that user to install Git would send them to fix something that is not
  // broken, and swallowing the key would drop the only diagnosis the probe got.
  const missing = need(decideGitGuidance({ probe: { ...PROBE_BASE, errorKey: 'error.git_not_found' }, windows: false }));
  assert.equal(missing.kind, 'missing', 'git_not_found is the install-guidance arm');
  assert.equal(missing.titleKey, 'app.gitGuide.titleMissing', 'the missing arm titles itself as such');
  assert.equal(missing.bodyKey, 'error.git_not_found', 'the engine key is the body — resolved through the merged engine catalog');

  // The two non-`git_not_found` keys are the ones `adapters/cli.rs` actually
  // mints (`error.git_failed` at :333, `error.git_unparsable_version` at :338)
  // rather than invented stand-ins: this loop is also the only place that proves
  // those two codes reach real copy through the merged engine catalogue, which a
  // made-up spelling could never show. The marked key stays untranslatable on
  // purpose — it is the forward-compatibility arm (an `error.*` key added after
  // this file was written must still take the probeError branch). It is namespaced
  // `error.` rather than something invented because a key in a namespace the
  // catalogue already serves is the case that can genuinely outdate this file.
  for (const errorKey of ['error.git_failed', 'error.git_unparsable_version', 'error.__unknown__.future_key']) {
    const got = need(decideGitGuidance({ probe: { ...PROBE_BASE, errorKey }, windows: false }));
    assert.equal(got.kind, 'probeError', `${errorKey} means git exists but misbehaved, never "install Git"`);
    assert.equal(got.bodyKey, errorKey, `the body must be the engine key verbatim, got ${got.bodyKey}`);
    assert.equal(got.titleKey, 'app.gitGuide.titleBroken', `${errorKey} titles itself as a broken-git banner`);
  }
});

test('a version-only unsupported verdict is the too-old arm and carries the DTO thresholds, not UI-side version literals', () => {
  // The magic-number rule: "supported" has one definition, computed in the
  // engine (core/src/api/mod.rs), and minimum/recommended ship as data. If this
  // test ever needs editing because the args changed shape, the DTO contract
  // broke — do not fix it by hardcoding here.
  const probe: GitProbeLike = { ...PROBE_BASE, version: '2.10.1', minimum: '2.23.0', recommended: '2.47.0' };
  const got = need(decideGitGuidance({ probe, windows: false }));
  assert.equal(got.kind, 'tooOld', 'unsupported without an error key is the below-minimum case');
  assert.equal(got.titleKey, 'app.gitGuide.titleTooOld', 'too old titles itself as such');
  assert.equal(got.bodyKey, 'app.gitGuide.bodyTooOld', 'the copy lives in the app catalog, not the engine');
  assert.deepEqual(got.bodyArgs, { minimum: '2.23.0', recommended: '2.47.0' }, 'thresholds ride through from the DTO verbatim');
});

test('wslDistro passes through only on Windows, and stays null when no distro was reported', () => {
  // The WSL copy promises the detected distro cannot be the executable this app
  // shells out to — on Linux/macOS there is no WSL to talk about, so the flag
  // must be structurally null even if the engine happened to report one.
  const probe: GitProbeLike = { ...PROBE_BASE, errorKey: 'error.git_not_found' };
  assert.equal(decideGitGuidance({ probe, windows: false, wslDistro: 'Ubuntu' })?.wslDistro, null, 'non-Windows drops even a reported distro');
  assert.equal(decideGitGuidance({ probe, windows: true })?.wslDistro, null, 'Windows without a reported distro stays null');
  assert.equal(decideGitGuidance({ probe, windows: true, wslDistro: null })?.wslDistro, null, 'an explicit null distro stays null');
  assert.equal(decideGitGuidance({ probe, windows: true, wslDistro: 'Ubuntu' })?.wslDistro, 'Ubuntu', 'Windows with a reported distro forwards it');
});

test('a missing version field is null, never a fallback string like "unknown"', () => {
  // gitGuidance.ts:41-43: null means "the i18n copy owns the unknown wording".
  // A UI-side 'unknown' literal would be untranslated English on every locale.
  for (const version of [undefined, null] as const) {
    const probe: GitProbeLike = { ...PROBE_BASE, errorKey: 'error.git_not_found', version };
    assert.equal(decideGitGuidance({ probe, windows: false })?.version, null, `version=${String(version)} must map to null, not a sentinel string`);
  }
  const kept = need(decideGitGuidance({ probe: { ...PROBE_BASE, version: '2.9.0' }, windows: false }));
  assert.equal(kept.version, '2.9.0', 'a detected version rides through verbatim');
});

test('every banner field is a message key or data — no finished user-facing copy ever leaves this module', () => {
  // The keycapture contract: translation happens at render time, so a decision
  // time string here would freeze the wrong language into the decision. Key
  // shape check: dotted identifiers, no spaces, no CJK, from the app catalog or
  // the engine catalog.
  const cases: GitGuidance[] = [
    need(decideGitGuidance({ probe: { ...PROBE_BASE, errorKey: 'error.git_not_found' }, windows: true, wslDistro: 'Ubuntu' })),
    // `__unknown__` is the gate's probe marker (see UNKNOWN_MARKER in
    // scripts/check-i18n.mjs): this arm needs an `error.*`-namespaced key that no
    // locale defines, which is exactly what an engine key minted after this file
    // was written looks like from the UI's side.
    need(decideGitGuidance({ probe: { ...PROBE_BASE, errorKey: 'error.__unknown__.future_key' }, windows: false })),
    need(decideGitGuidance({ probe: PROBE_BASE, windows: false })),
  ];
  for (const got of cases) {
    for (const key of [got.titleKey, got.bodyKey]) {
      // Dotted identifier: no spaces, no CJK — anything else is finished copy
      // leaking out of a module that must speak in keys only.
      assert.match(key, /^[A-Za-z0-9_.-]+$/, `${got.kind}: key ${key} must be a dotted message key, not copy`);
      // Known namespaces: our own catalog or the merged engine catalog. A new
      // prefix means a new catalog joined the merge — register it here on purpose.
      assert.ok(/^(app\.gitGuide\.|error\.|git\.|fetch\.|core\.)/.test(key), `${got.kind}: unexpected key namespace ${key}`);
    }
    for (const value of Object.values(got.bodyArgs)) {
      assert.equal(typeof value, 'string', `${got.kind}: bodyArgs must stay string data`);
    }
  }
});
