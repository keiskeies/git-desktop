/**
 * Unit tests for lib/remoteWeb — the 「Open in Browser」 planner (DESIGN.md 2.12.6).
 *
 * The security contract is what gets asserted as behaviour: only http/https as a
 * PARSED scheme ever produces a plan; credentials never survive into the emitted
 * URL (checked by substring, not by shape); refusals are typed per category, so
 * the UI can word them differently and no generic "invalid" can hide a
 * code-execution transport like `ext::`.
 */
import '../../__tests__/harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { planRemoteWebPage, REMOTE_WEB_REFUSAL_KEYS } from '../remoteWeb';
import { context_en, context_zh } from '../../i18n/locales/context';

test('https happy path passes through unchanged', () => {
  assert.deepEqual(planRemoteWebPage('https://github.com/org/repo'), {
    status: 'open',
    url: 'https://github.com/org/repo',
  });
});

test('scp-like form becomes an https page, login dropped', () => {
  assert.deepEqual(planRemoteWebPage('git@github.com:org/repo.git'), {
    status: 'open',
    url: 'https://github.com/org/repo',
  });
  // The scp form is legitimate without a login too.
  assert.deepEqual(planRemoteWebPage('github.com:org/repo'), {
    status: 'open',
    url: 'https://github.com/org/repo',
  });
});

test('trailing .git is stripped, case-insensitively', () => {
  assert.deepEqual(planRemoteWebPage('https://github.com/org/repo.git'), {
    status: 'open',
    url: 'https://github.com/org/repo',
  });
  assert.deepEqual(planRemoteWebPage('https://host/org/repo.GIT'), {
    status: 'open',
    url: 'https://host/org/repo',
  });
});

test('embedded credentials never reach the planned URL', () => {
  const plan = planRemoteWebPage('https://user:ghp_supersecret@github.com/org/repo.git');
  assert.equal(plan.status, 'open');
  assert.ok(plan.status === 'open');
  assert.equal(plan.url, 'https://github.com/org/repo');
  assert.ok(!plan.url.includes('user'));
  assert.ok(!plan.url.includes('ghp_supersecret'));
  // The urlmask convention: split at the LAST '@', so an at-sign inside the
  // password cannot smuggle userinfo past the cut.
  const tricky = planRemoteWebPage('https://u:pa@ss@github.com/org/repo');
  assert.ok(tricky.status === 'open');
  assert.equal(tricky.url, 'https://github.com/org/repo');
});

test('http stays allowed', () => {
  assert.deepEqual(planRemoteWebPage('http://internal.example/team/project'), {
    status: 'open',
    url: 'http://internal.example/team/project',
  });
});

test('non-browser transports are refused with the transport reason', () => {
  for (const url of [
    'file:///srv/repos/secret',
    'ssh://git@github.com/org/repo.git',
    'git+ssh://git@github.com/org/repo.git',
    // A configured remote can carry an ext:: transport; it must be refused as a
    // transport, not mangled, and must never reach a shell here.
    'ext::sh -c touch% /tmp/pwned',
  ]) {
    assert.deepEqual(planRemoteWebPage(url), { status: 'refused', reason: 'unsupported-transport' }, url);
  }
});

test('scheme matching is case-insensitive and parses, not prefixes', () => {
  assert.deepEqual(planRemoteWebPage('HTTPS://GitHub.com/Org/Repo'), {
    status: 'open',
    url: 'https://GitHub.com/Org/Repo',
  });
  // A host that merely *starts with* a bad scheme word is not a scheme test.
  assert.deepEqual(planRemoteWebPage('https://ssh.example.com/org/repo'), {
    status: 'open',
    url: 'https://ssh.example.com/org/repo',
  });
});

test('ports survive on both forms', () => {
  assert.deepEqual(planRemoteWebPage('https://git.corp.example:8443/org/repo.git'), {
    status: 'open',
    url: 'https://git.corp.example:8443/org/repo',
  });
  assert.deepEqual(planRemoteWebPage('http://[::1]:3000/org/repo'), {
    status: 'open',
    url: 'http://[::1]:3000/org/repo',
  });
});

test('paths deeper than the repository page truncate to two segments', () => {
  assert.deepEqual(planRemoteWebPage('https://github.com/org/repo/tree/main/src/app.ts'), {
    status: 'open',
    url: 'https://github.com/org/repo',
  });
  assert.deepEqual(planRemoteWebPage('https://host/only-one-segment'), {
    status: 'open',
    url: 'https://host/only-one-segment',
  });
  // Leading empty segments (doubled slashes) do not consume the budget.
  assert.deepEqual(planRemoteWebPage('https://host//org/repo//'), {
    status: 'open',
    url: 'https://host/org/repo',
  });
});

test('empty and garbage inputs are refused as not-a-url', () => {
  for (const value of ['', '   ', 'not a url at all', 'github.com/org/repo', 'C:\\repos\\myrepo', '/srv/git/repo.git']) {
    assert.deepEqual(planRemoteWebPage(value), { status: 'refused', reason: 'not-a-url' }, value);
  }
});

test('a scheme-form URL without an authority is refused as no-host', () => {
  for (const value of ['https:', 'https://', 'https:/org/repo.git']) {
    assert.deepEqual(planRemoteWebPage(value), { status: 'refused', reason: 'no-host' }, value);
  }
});

test('refusal reasons are distinct per category, never one generic bucket', () => {
  const transport = planRemoteWebPage('ssh://git@host/org/repo');
  const noHost = planRemoteWebPage('https://');
  const notUrl = planRemoteWebPage('nonsense');
  assert.equal(transport.status, 'refused');
  assert.equal(noHost.status, 'refused');
  assert.equal(notUrl.status, 'refused');
  assert.ok(transport.status === 'refused' && noHost.status === 'refused' && notUrl.status === 'refused');
  const reasons = new Set([transport.reason, noHost.reason, notUrl.reason]);
  assert.equal(reasons.size, 3);
});

test('every refusal reason maps to copy present in both locales', () => {
  for (const [reason, key] of Object.entries(REMOTE_WEB_REFUSAL_KEYS)) {
    assert.match(key, /^context\./, reason);
    const leaf = key.slice('context.'.length);
    assert.ok(leaf in context_en, `${key} missing from en-US`);
    assert.ok(leaf in context_zh, `${key} missing from zh-CN`);
  }
  assert.equal(new Set(Object.values(REMOTE_WEB_REFUSAL_KEYS)).size, Object.keys(REMOTE_WEB_REFUSAL_KEYS).length);
});
