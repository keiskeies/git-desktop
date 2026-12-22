/**
 * Unit tests for the welcome-page Git guidance decisions (DESIGN.md 2.13.2-1).
 *
 * What each assertion falsifies:
 * - the healthy-verdict tests fail the moment a healthy probe starts showing a
 *   banner (the old zero-handling bug inverted);
 * - the missing/broken split fails if an error key is swallowed or folded into
 *   the optimistic "install Git" arm;
 * - the too-old test fails if thresholds or the detected version stop being
 *   DTO pass-throughs (the magic-number ban: the fixtures use neutral tokens, so
 *   any hardcoded version string cannot satisfy them);
 * - the WSL tests fail if the note leaks onto non-Windows hosts, or if its copy
 *   stops saying a WSL git cannot be the executable this app uses (the wording
 *   baseline owned by settings.capWslHint).
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { changeLanguage, i18n } from '../../i18n/index';
import { decideGitGuidance, gitNeedsGuidance, type GitGuidance, type GitProbeLike } from '../gitGuidance';

/** The shimmed assert.ok does not narrow; a throwing unwrap keeps tsc honest. */
const need = (guidance: GitGuidance | null): GitGuidance => {
  if (!guidance) throw new Error('expected guidance, got null');
  return guidance;
};

// Neutral tokens instead of version numbers: a hardcoded version in the code
// under test could not coincidentally equal these.
const HEALTHY = { verdict: 'supported' as const, version: 'VER', minimum: 'MIN', recommended: 'REC' };
const MISSING = {
  verdict: 'unsupported' as const,
  version: null,
  minimum: 'MIN',
  recommended: 'REC',
  errorKey: 'error.git_not_found',
};

test('gitGuidance: supported and recommended verdicts show no guidance at all', () => {
  for (const verdict of ['supported', 'recommended'] as const) {
    const probe: GitProbeLike = { ...HEALTHY, verdict };
    assert.equal(gitNeedsGuidance(probe), false);
    assert.equal(decideGitGuidance({ probe, windows: true, wslDistro: 'DISTRO' }), null);
  }
});

test('gitGuidance: a probe that could not spawn git is the install-guidance arm', () => {
  const guidance = need(decideGitGuidance({ probe: MISSING, windows: false }));
  assert.equal(guidance.kind, 'missing');
  assert.equal(guidance.titleKey, 'app.gitGuide.titleMissing');
  // The body stays the engine's own explanation key — no second copy path.
  assert.equal(guidance.bodyKey, 'error.git_not_found');
  // Version unknown is a null pass-through; the renderer picks the i18n wording.
  assert.equal(guidance.version, null);
});

test('gitGuidance: any other error key is its own arm and is never swallowed', () => {
  for (const errorKey of ['error.git_failed', 'error.git_unparsable_version']) {
    const guidance = need(decideGitGuidance({ probe: { ...MISSING, errorKey }, windows: false }));
    assert.equal(guidance.kind, 'probeError');
    assert.equal(guidance.titleKey, 'app.gitGuide.titleBroken');
    assert.equal(guidance.bodyKey, errorKey);
  }
});

test('gitGuidance: too old carries minimum, recommended and the detected version from the DTO', () => {
  const probe: GitProbeLike = { ...HEALTHY, verdict: 'unsupported', version: 'VER' };
  const guidance = need(decideGitGuidance({ probe, windows: false }));
  assert.equal(guidance.kind, 'tooOld');
  assert.equal(guidance.titleKey, 'app.gitGuide.titleTooOld');
  assert.deepEqual(guidance.bodyArgs, { minimum: 'MIN', recommended: 'REC' });
  assert.equal(guidance.version, 'VER');
});

test('gitGuidance: the WSL note only appears on Windows with a reported distro', () => {
  const probe: GitProbeLike = { ...HEALTHY, verdict: 'unsupported', version: 'VER' };
  assert.equal(decideGitGuidance({ probe, windows: false, wslDistro: 'DISTRO' })?.wslDistro, null);
  assert.equal(decideGitGuidance({ probe, windows: true })?.wslDistro, null);
  assert.equal(decideGitGuidance({ probe, windows: true, wslDistro: 'DISTRO' })?.wslDistro, 'DISTRO');
});

test('gitGuidance: guidance is a key+args record; both locales render it and args interpolate', async () => {
  await changeLanguage('en-US');
  const probe: GitProbeLike = { ...HEALTHY, verdict: 'unsupported', version: 'VER' };
  const guidance = need(decideGitGuidance({ probe, windows: true, wslDistro: 'DISTRO' }));
  assert.equal(i18n.t(guidance.titleKey), 'Git is too old');
  assert.equal(i18n.t('app.gitGuide.titleMissing'), 'Git is not available');
  const englishBody = String(i18n.t(guidance.bodyKey, guidance.bodyArgs));
  assert.match(englishBody, /MIN/);
  assert.match(englishBody, /REC/);
  assert.ok(!englishBody.includes('{{'), 'every placeholder must interpolate');
  assert.equal(String(i18n.t('app.gitGuide.versionLine', { version: guidance.version })), 'Detected: Git VER');
  const wslNote = String(i18n.t('app.gitGuide.wslNote', { distro: 'DISTRO' }));
  assert.match(wslNote, /WSL/);
  assert.match(wslNote, /DISTRO/);
  // Absent version renders localized copy, never a literal "unknown".
  assert.notEqual(i18n.t('app.gitGuide.versionUnknown'), 'app.gitGuide.versionUnknown');
  assert.ok(!i18n.t('app.gitGuide.versionUnknown').includes('unknown'));

  await changeLanguage('zh-CN');
  assert.notEqual(String(i18n.t(guidance.bodyKey, guidance.bodyArgs)), englishBody);
  // The WSL wording baseline (settings.capWslHint): reporting only, never selectable.
  assert.match(String(i18n.t('app.gitGuide.wslNote', { distro: 'DISTRO' })), /不能作为本应用调用的可执行文件/);
  // The engine body keys for the missing/broken arms exist in zh too.
  assert.notEqual(i18n.t('error.git_not_found'), 'error.git_not_found');
  await changeLanguage('en-US');
});
