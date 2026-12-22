import type { GitSupport } from '../api/types';

/**
 * Welcome-page Git guidance decisions (DESIGN.md 2.13.2-1: 「检测 Git（缺失给安装
 * 引导；Windows 提示 WSL 备选并显示版本）」).
 *
 * Pure by design: the UI test harness only tests pure functions, and keeping the
 * verdict-to-banner mapping out of the component means the welcome page renders a
 * key+args record translated at render time (the keycapture contract), never text
 * produced at decision time.
 *
 * Deliberately no version comparison here and no version literal anywhere: the
 * engine computes the verdict (GitProbeDto.verdict) and ships minimum/recommended
 * as data, so "supported" has exactly one definition between this page, the
 * settings page and the command lane that enforces it (core/src/api/mod.rs).
 */

/** The part of `GitProbeDto` the decision reads; structural so tests pass fixtures. */
export interface GitProbeLike {
  readonly verdict: GitSupport;
  readonly version?: string | null;
  readonly minimum: string;
  readonly recommended: string;
  readonly errorKey?: string | null;
}

/**
 * The exact key the engine mints when the configured executable could not be
 * spawned at all (core/src/adapters/cli.rs `GitError::new("E_GIT_UNAVAILABLE",
 * "error.git_not_found")`, surfaced through `probe()`'s `error_key`, cli.rs
 * probe()). Any *other* error key means git ran and answered wrongly (failed,
 * unparsable version) — a different banner than "install Git".
 */
const GIT_NOT_FOUND_KEY = 'error.git_not_found';

/** Which guidance the welcome page shows; one arm per DESIGN 2.13.2-1 situation. */
export type GitGuidanceKind = 'missing' | 'tooOld' | 'probeError';

/**
 * A render-time banner record: keys plus DTO-sourced args, never translated text.
 * `version` is the raw `GitProbeDto.version` (null → i18n "unknown" copy, never a
 * hardcoded fallback string); `wslDistro` is set only on Windows when the engine
 * actually reported a distribution, and the copy around it must keep saying that
 * such a git cannot be the executable this app shells out to (same wording
 * contract as settings.capWslHint).
 */
export interface GitGuidance {
  kind: GitGuidanceKind;
  titleKey: string;
  bodyKey: string;
  bodyArgs: Record<string, string>;
  version: string | null;
  wslDistro: string | null;
}

export interface GitGuidanceInput {
  probe: GitProbeLike;
  /** `hostPlatform() === 'windows'`; the WSL line is Windows-only. */
  windows: boolean;
  /** `GitCapabilitiesDto.wslDistro`; fetch it only when `gitNeedsGuidance` said so. */
  wslDistro?: string | null;
}

/**
 * Whether the probe is bad enough to deserve the banner. 'supported' and
 * 'recommended' keep the welcome page exactly as it was; 'unsupported' covers
 * both "too old" (version parsed, below minimum) and "could not probe git"
 * (`error_key` set) — the engine's default verdict when the probe failed.
 */
export function gitNeedsGuidance(probe: GitProbeLike): boolean {
  return probe.verdict === 'unsupported';
}

/**
 * Map a probe (plus platform and WSL detection) to the banner to show, or null
 * for "no guidance — the welcome page stays as it is". A failed probe call is
 * not modelled here: the caller only invokes this with a returned DTO, because
 * a transport failure says nothing about git and must not claim Git is missing.
 */
export function decideGitGuidance(input: GitGuidanceInput): GitGuidance | null {
  const { probe } = input;
  if (!gitNeedsGuidance(probe)) return null;
  const errorKey = probe.errorKey ?? null;
  if (errorKey) {
    // Found-but-broken and missing both show the engine's own explanation
    // untranslated-by-us (the key resolves through the merged engine catalog);
    // swallowing it would hide the only diagnosis the probe produced.
    const missing = errorKey === GIT_NOT_FOUND_KEY;
    return {
      kind: missing ? 'missing' : 'probeError',
      titleKey: missing ? 'app.gitGuide.titleMissing' : 'app.gitGuide.titleBroken',
      bodyKey: errorKey,
      bodyArgs: {},
      version: probe.version ?? null,
      wslDistro: input.windows ? (input.wslDistro ?? null) : null,
    };
  }
  return {
    kind: 'tooOld',
    titleKey: 'app.gitGuide.titleTooOld',
    // The actual detected version rides in the version line (rendered from
    // `version` below), so the body only needs the engine's thresholds.
    bodyKey: 'app.gitGuide.bodyTooOld',
    bodyArgs: { minimum: probe.minimum, recommended: probe.recommended },
    version: probe.version ?? null,
    wslDistro: input.windows ? (input.wslDistro ?? null) : null,
  };
}
