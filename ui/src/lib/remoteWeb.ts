/**
 * Pure logic behind the Remote node's 「Open in Browser」 entry (DESIGN.md 2.12.6).
 *
 * What the browser is asked to open is derived from a remote URL the repository —
 * or anyone who later owns that working copy — chose. The entry therefore treats
 * that URL as untrusted input:
 *
 * 1. Scheme allowlist. The parsed scheme must be http or https. A configured
 *    remote can legitimately carry `file://`, `ssh://`, `git+ssh://` or even an
 *    `ext::sh -c …` transport (the latter executes commands when *fetched*; it
 *    must never reach a shell or a browser here), so the scheme is a parsed
 *    token compared case-insensitively — never a substring or prefix test.
 *    Disallowed transports are refused with a typed reason, never rewritten to
 *    something the user did not write.
 * 2. No credentials to the browser. `RemoteEntryDto.url` is already masked
 *    engine-side (`git_core::domain::urlmask::mask_remote_url`), and copy-URL
 *    follows the same precedent (`remotes.copyUrlMasked`); this module strips
 *    userinfo again so the plan is safe even when handed a raw URL.
 * 3. Web-page shape. A remote addresses the repository; the browser should land
 *    on the repository page. SCP-like `git@github.com:org/repo` becomes
 *    `https://github.com/org/repo`, a trailing `.git` goes, and the path keeps at
 *    most two leading non-empty segments — the repository web-page shape on the
 *    hosts this targets (GitHub/GitLab/Bitbucket/Gitea all serve repos at
 *    /org/repo), which is where the constant 2 comes from. A deeper URL
 *    (`/org/repo/tree/main/x`) truncates rather than deep-links.
 *
 * Refusals are data (`RemoteWebRefusal`); the matching i18n key is looked up by
 * the caller through REMOTE_WEB_REFUSAL_KEYS. No English sentences live here,
 * and the module imports nothing — no React, no i18n, no api — so it stays unit
 * testable and taint-free.
 */

/** Parsed-transport refusal categories; each renders its own i18n copy. */
export type RemoteWebRefusal = 'unsupported-transport' | 'no-host' | 'not-a-url';

export type RemoteWebPlan =
  | { readonly status: 'open'; readonly url: string }
  | { readonly status: 'refused'; readonly reason: RemoteWebRefusal };

/** Refusal → i18n key (context namespace); copy lives only in the locales. */
export const REMOTE_WEB_REFUSAL_KEYS: Readonly<Record<RemoteWebRefusal, string>> = {
  'unsupported-transport': 'context.openBrowserRefusedTransport',
  'no-host': 'context.openBrowserRefusedNoHost',
  'not-a-url': 'context.openBrowserRefusedNotUrl',
};

/**
 * RFC 3986 allows digits, `+`, `-`, `.` after the leading letter. The lower bound
 * of two is deliberate — the same one `core/src/domain/urlmask.rs` documents:
 * a lone letter followed by `:` is a Windows drive letter (`C:\repos\x`), not a scheme.
 */
function schemeOf(value: string): string | null {
  const colon = value.indexOf(':');
  if (colon < 2) return null;
  const scheme = value.slice(0, colon);
  const isAllowed = (c: string) =>
    (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c === '+' || c === '-' || c === '.';
  let ok = /^[A-Za-z]/.test(scheme);
  for (const c of scheme) {
    if (!isAllowed(c)) {
      ok = false;
      break;
    }
  }
  return ok ? scheme.toLowerCase() : null;
}

/** Drop `user[:password]@` (cut at the LAST `@`, the urlmask convention). */
function stripUserinfo(authority: string): string {
  const at = authority.lastIndexOf('@');
  return at >= 0 ? authority.slice(at + 1) : authority;
}

/** Refuse anything that could hand a shell metacharacter or a stray delimiter to the opener. */
function isSafeHost(authority: string): boolean {
  if (authority.length === 0) return false;
  let host = authority;
  let port = '';
  if (authority.startsWith('[')) {
    // IPv6 literal: `[...]` then optionally `:port`.
    const end = authority.indexOf(']');
    if (end < 0) return false;
    host = authority.slice(0, end + 1);
    const rest = authority.slice(end + 1);
    if (rest.length > 0) {
      if (!rest.startsWith(':')) return false;
      port = rest.slice(1);
    }
  } else {
    const colon = authority.indexOf(':');
    if (colon >= 0) {
      host = authority.slice(0, colon);
      port = authority.slice(colon + 1);
    }
  }
  if (host.length === 0) return false;
  if (port.length > 0 && !/^[0-9]+$/.test(port)) return false;
  for (const c of host) {
    const ok =
      (c >= 'a' && c <= 'z') ||
      (c >= 'A' && c <= 'Z') ||
      (c >= '0' && c <= '9') ||
      // IPv6 literals arrive bracketed, so brackets, the group separator and the
      // compression shorthand are legitimate host characters.
      c === '.' || c === '-' || c === '_' || c === ':' || c === '[' || c === ']' || c === '%';
    if (!ok) return false;
  }
  return true;
}

/**
 * Path characters the opener may ever see: RFC 3986 pchar plus the `/` the
 * segment join restores. Spaces, quotes, control bytes and bare `[`/`]` are
 * rejected — a URL that needs them is junk for our purposes, not something to
 * re-encode.
 */
function isSafePath(text: string): boolean {
  for (const c of text) {
    const ok =
      (c >= 'a' && c <= 'z') ||
      (c >= 'A' && c <= 'Z') ||
      (c >= '0' && c <= '9') ||
      "-._~!$&'()*+,;=:@%/".includes(c);
    if (!ok) return false;
  }
  return true;
}

/** Keep at most the two leading non-empty path segments — see the header for the sourcing. */
function repositoryPath(pathAndQuery: string): string {
  const path = pathAndQuery.split(/[?#]/)[0];
  const segments: string[] = [];
  for (const raw of path.split('/')) {
    if (raw.length === 0) continue;
    if (segments.length < 2) segments.push(raw);
    else break;
  }
  if (segments.length === 0) return '';
  let last = segments[segments.length - 1];
  // Bare `.git` is its own path name, so the suffix rule only applies to the final repo segment.
  if (last.toLowerCase().endsWith('.git')) last = last.slice(0, -4);
  if (last.length > 0) segments[segments.length - 1] = last;
  return '/' + segments.join('/');
}

/**
 * Decide what the browser would open for `rawUrl`. Empty or blank input counts
 * as `not-a-url`; the menu separately disables the entry when the remote has no
 * URL at all, so a refusal always means "there is a URL and it cannot be opened".
 */
export function planRemoteWebPage(rawUrl: string): RemoteWebPlan {
  const value = rawUrl.trim();
  if (value.length === 0) return { status: 'refused', reason: 'not-a-url' };
  const scheme = schemeOf(value);
  if (scheme === 'http' || scheme === 'https') {
    let rest = value.slice(scheme.length + 1);
    if (!rest.startsWith('//')) {
      // `https:/org/repo.git` or `http:org/repo.git` — missing the authority entirely.
      return { status: 'refused', reason: 'no-host' };
    }
    rest = rest.slice(2);
    const boundary = rest.search(/[/?#]/);
    const authority = stripUserinfo(boundary === -1 ? rest : rest.slice(0, boundary));
    const path = repositoryPath(boundary === -1 ? '' : rest.slice(boundary));
    if (!isSafeHost(authority) || !isSafePath(path)) return { status: 'refused', reason: 'no-host' };
    return { status: 'open', url: `${scheme}://${authority}${path}` };
  }
  // Not http(s). Try the SCP-like push/pull form `[user@]host:path` — git
  // itself reads `github.com:org/repo` as ssh even though RFC 3986 would parse
  // `github.com` as a (dotted) scheme, and no git transport scheme ever
  // contains a dot. Only a dotted host counts: a single label before `:`
  // (`ext:`, `C:`) is a scheme or a drive letter, and refusing beats guessing.
  const colon = value.indexOf(':');
  if (colon > 0 && !value.slice(0, colon).includes('/')) {
    const loginAt = value.slice(0, colon).lastIndexOf('@');
    const host = value.slice(loginAt + 1, colon);
    const path = value.slice(colon + 1);
    if (host.includes('.') && isSafeHost(host) && path.length > 0 && isSafePath(repositoryPath(path))) {
      return { status: 'open', url: `https://${host}${repositoryPath(path)}` };
    }
  }
  if (scheme !== null) return { status: 'refused', reason: 'unsupported-transport' };
  return { status: 'refused', reason: 'not-a-url' };
}
