/**
 * Gate tests for `lib/protectedBranches.ts` — the UI mirror of the engine's
 * `ProtectedBranches` in core/src/domain/protected.rs. Every assertion names the
 * Rust test or source line it mirrors, so a drift between the two matchers shows
 * up red here instead of silently letting the menu offer a write the engine will
 * refuse (or hiding one it would allow). The mirror is a pre-flight hint only —
 * the router's `refuse_if_head_protected` stays the authority either way.
 */
import './harness.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';

import { defaultSettings } from '../api/types';
import type { RepositoryOverrides, Settings } from '../api/types';
import {
  matchProtectedPattern,
  matchingProtectedPattern,
  normalizeProtectedPatterns,
  protectedPatternFor,
} from '../lib/protectedBranches';

const REPO = 'D:/repo/a';
const OTHER = 'D:/repo/b';

/** One settings document with `overrides` registered for REPO (fresh per call — the scoped cache keys on identity). */
function settingsWith(overrides: RepositoryOverrides, git?: Partial<Settings['git']>): Settings {
  const settings = defaultSettings();
  settings.git = { ...settings.git, ...git };
  settings.repositories = { [REPO]: overrides };
  return settings;
}

test('exact match plus trailing wildcard, near-miss negatives stay free (Rust exact_and_wildcard_matching)', () => {
  const patterns = ['main', 'release/*', '  '];
  assert.equal(matchingProtectedPattern(patterns, 'main'), 'main');
  assert.equal(matchingProtectedPattern(patterns, 'release/1.2'), 'release/*');
  assert.equal(matchingProtectedPattern(patterns, 'feature/login'), null);
  // The near miss that matters: `main` never protects `mainline` — an exact entry is
  // not a prefix, only a `*`-terminated one is (protected.rs:49-57).
  assert.equal(matchingProtectedPattern(patterns, 'mainline'), null);
});

test('bare "*" protects anything (Rust star_protects_everything)', () => {
  assert.equal(matchProtectedPattern('*', 'any/thing'), true);
  assert.equal(matchingProtectedPattern(['*'], 'anything'), '*');
  assert.equal(matchingProtectedPattern(['*'], 'release/2.0'), '*');
});

test('matching is case-sensitive (Rust matching_is_case_sensitive)', () => {
  // Ref names are case-sensitive, so `Main` does not protect `main`.
  assert.equal(matchingProtectedPattern(['Main'], 'main'), null);
  assert.equal(matchingProtectedPattern(['Main'], 'Main'), 'Main');
});

test('blank/whitespace entries are ignored and duplicates behave (Rust duplicates_and_blank_patterns_are_removed)', () => {
  // ProtectedBranches::new trims, drops the blanks, sorts and dedups (protected.rs:10-19).
  assert.deepEqual(normalizeProtectedPatterns([' main ', '', 'main', '\t']), ['main']);
  assert.equal(matchingProtectedPattern([' main ', '', 'main', '  '], 'main'), 'main');
  assert.equal(matchingProtectedPattern([' main ', '', 'main', '  '], 'dev'), null);
});

test('the answer names the rule that fired (Rust matching_pattern_names_the_rule_that_fired)', () => {
  const patterns = ['release/*', 'main'];
  assert.equal(matchingProtectedPattern(patterns, 'release/2.0'), 'release/*');
  assert.equal(matchingProtectedPattern(patterns, 'main'), 'main');
  assert.equal(matchingProtectedPattern(patterns, 'dev'), null);
});

test('the rule named is the first one in byte order, as ProtectedBranches::new sorts before matching', () => {
  // Rust sorts by UTF-8 byte order before the first-match walk: 'rel*' precedes
  // 'release/*' ('*' 0x2A < 'e' 0x65), so on `release/2.0` the engine's context names
  // 'rel*' — the mirror has to name the same rule or the hint contradicts the toast.
  assert.equal(matchingProtectedPattern(['release/*', 'rel*'], 'release/2.0'), 'rel*');
});

test('matchProtectedPattern mirrors match_pattern, leading/embedded "*" stays literal (protected.rs:49-57)', () => {
  assert.equal(matchProtectedPattern('release/*', 'release/'), true, 'the prefix keeps the part before the star');
  assert.equal(matchProtectedPattern('release/*', 'rel'), false);
  // strip_suffix only ever peels the tail: a leading or embedded star is an ordinary character.
  assert.equal(matchProtectedPattern('*main', 'main'), false);
  assert.equal(matchProtectedPattern('*main', '*main'), true);
  assert.equal(matchProtectedPattern('re*ase', 'release'), false);
});

test('an empty list protects nothing (Rust empty_scope_protects_nothing)', () => {
  assert.equal(matchingProtectedPattern([], 'main'), null);
  // The shipped default protects nothing at all (defaultSettings mirrors the empty Rust default).
  assert.equal(protectedPatternFor(defaultSettings(), REPO, 'main'), null);
});

test('scope helper: a repository override replaces the global list (Settings::effective, settings.rs)', () => {
  const settings = settingsWith({ protectedBranches: ['trunk'] }, { protectedBranches: ['main'] });
  assert.equal(protectedPatternFor(settings, REPO, 'trunk'), 'trunk');
  // *Replaces*, not extends: global `main` is unprotected at REPO once the repo carries its own list.
  assert.equal(protectedPatternFor(settings, REPO, 'main'), null);
  // The global list still rules everywhere else, including the no-active-tab read.
  assert.equal(protectedPatternFor(settings, OTHER, 'main'), 'main');
  assert.equal(protectedPatternFor(settings, null, 'main'), 'main');
});

test('an explicitly empty override protects nothing even while the global list would (Rust empty_scope_protects_nothing through Settings::effective)', () => {
  // The load-bearing asymmetry: the override *key being present* is the decision
  // (override_matching_global_value_still_counts_as_overridden), so a repo that set
  // the list to [] opts out even though the global document would still protect main.
  const settings = settingsWith({ protectedBranches: [] }, { protectedBranches: ['main'] });
  assert.equal(protectedPatternFor(settings, REPO, 'main'), null);
  assert.equal(protectedPatternFor(settings, OTHER, 'main'), 'main');
});

test('detached HEAD carries no guard (the router refuses only when head().branch is Some)', () => {
  const settings = settingsWith({}, { protectedBranches: ['main'] });
  assert.equal(protectedPatternFor(settings, REPO, null), null);
  assert.equal(protectedPatternFor(settings, REPO, undefined), null);
});
