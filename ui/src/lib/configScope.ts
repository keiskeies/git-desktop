import type { IdentitySource } from '../api/types';

/**
 * The copy key naming the git config layer a value came from.
 *
 * Keyed by the wire union rather than composed at runtime, for two reasons the
 * gates depend on: TypeScript refuses to build the table when the engine adds a
 * sixth layer, and `scripts/check-i18n.mjs` only proves copy exists for a key it
 * can read as a literal. A `common.scope${source}` template would silently render
 * `common.scopeWorktree` on screen the day a layer is renamed.
 *
 * Shared by every surface that attributes a config value to a layer (log's commit
 * identity chip, the commit-template tooltip) so one vocabulary answers the
 * question everywhere — see the comment on `common.scope*`.
 */
export const CONFIG_SCOPE_LABEL: Record<IdentitySource, string> = {
  local: 'common.scopeLocal',
  global: 'common.scopeGlobal',
  system: 'common.scopeSystem',
  worktree: 'common.scopeWorktree',
  command: 'common.scopeCommand',
};
