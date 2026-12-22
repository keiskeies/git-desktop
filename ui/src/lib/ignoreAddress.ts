/**
 * Which ignore file an edit request points at (DESIGN.md 2.11.1 「编辑入口」,
 * gap ④).
 *
 * The address grammar is the engine's (`domain/ignore.rs::parse_ignore_address`
 * — `.gitignore`, `<dir>/.gitignore`, `.git/info/exclude`) and the UI never
 * re-implements it: every helper here only *routes* a UI-visible fact (a rule's
 * provenance, a row's path) to one of those forms, and an unroutable fact
 * answers `null` rather than guessing. Whatever it does return goes to the
 * engine, which re-parses it and answers with the canonical spelling the editor
 * then works in — so a routing miss costs a menu row, never a wrong write.
 *
 * The one grammar rule mirrored here is the absolute-shape refusal, because that
 * rule *is* the product decision: `IgnoreRule.file` is absolute exactly when the
 * rule comes from the global `core.excludesFile` (domain/ignored.rs), and that
 * file is deliberately unaddressable — editing it would write into the user's
 * profile, a different blast radius than any repository operation. So an
 * absolute spelling is the honest "this editor cannot open that" answer, and the
 * row is absent rather than disabled: there is no in-app action that satisfies
 * it. The rest of the parser's path hygiene (`..`, `.`, repeated separators) is
 * left to the engine on purpose — a leftover oddity surfaces as the engine's own
 * `ignore.address.unsupported` sentence instead of a second, drifting validator.
 */

/** The address form git itself prints for a repo-level ignore file. */
export const ROOT_GITIGNORE_ADDRESS = '.gitignore';
/** The address form for the repo-local excludes file. */
export const EXCLUDE_ADDRESS = '.git/info/exclude';

/**
 * Route an ignore *rule's* provenance to the file that holds it.
 *
 * `ruleFile` is `IgnoreRuleDto.file` for the rule that hid an ignored path:
 * repository-relative when the rule lives in a `.gitignore` or the exclude file,
 * absolute when it comes from the global excludes file. Directory-less input
 * (`null`, empty) means git collapsed the provenance away — no row.
 */
export function ruleAddress(ruleFile: string | null | undefined): string | null {
  return route(ruleFile);
}

/**
 * Route a *worktree row's* path to the ignore file it is.
 *
 * The change tree can show a `.gitignore` as a row (modified, added or
 * untracked) at the root or in any directory. The exclude file's rows never
 * reach here — `session.rs::EXCLUDED_DIR_NAMES` drops `.git` from the untracked
 * listing — but it is answered anyway so menu code asks one question instead of
 * inlining a path pattern, and a future lane that does list it needs no change.
 */
export function worktreeAddress(path: string | null | undefined): string | null {
  return route(path);
}

/**
 * The single routing decision both entry points share: the same three address
 * forms, so the two exports cannot drift into two different grammars.
 *
 * Separator spelling is normalized before comparison (backslash → `/`) because
 * a provenance or platform path can arrive in either, and the engine normalizes
 * the same way; the comparison itself stays exact rather than collapsing
 * separators, since the values are engine-produced and already canonical.
 */
function route(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const spelled = raw.trim().replace(/\\/g, '/');
  if (spelled === ROOT_GITIGNORE_ADDRESS || spelled === EXCLUDE_ADDRESS) return spelled;
  if (isAbsoluteSpelling(spelled)) return null;
  // A scoped file keeps its directory: git resolves that file's patterns
  // relative to it, so `sub/.gitignore` is a different file with a different
  // effect than the root one and must not be folded onto it.
  if (spelled.endsWith(`/${ROOT_GITIGNORE_ADDRESS}`)) return spelled;
  return null;
}

/**
 * Mirror of the engine's absolute-spelling refusal: a leading `/` or any
 * component carrying a colon (`domain/ignore.rs`, which checks for a `:` in any
 * component rather than only a drive-letter prefix, so POSIX- and
 * Windows-absolute spellings fail the same way and `sub/C:/x` cannot pass as a
 * repository directory).
 */
function isAbsoluteSpelling(spelled: string): boolean {
  return spelled.startsWith('/') || spelled.split('/').some((component) => component.includes(':'));
}
