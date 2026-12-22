/**
 * Pure decision logic for the Git LFS panel (D88), deliberately React-free so
 * every honesty rule the DESIGN attaches to this lane can be pinned by a unit
 * test instead of asserted in prose:
 *
 * - an LFS-unavailable repository must never render as "this repository has no
 *   LFS files" (the pointer-only degrade, DESIGN.md 2.10.4);
 * - `partial` is never a success, `unverifiable` delivery is never green;
 * - `installPreview: null` hides the install action rather than disabling it;
 * - the `--force` option exists exactly when the engine's hook scan says so;
 * - `truncated` lists self-report their incompleteness; the UI never caps or
 *   slices counts itself — every number quoted here came from a DTO.
 *
 * Everything user-visible is returned as a message KEY (plus the context
 * i18next needs), never a sentence: screen copy lives in `i18n/locales/lfs.ts`
 * and engine copy in `engineMessages.ts`, and this module must stay renderable
 * from a test that never mounts i18next.
 */
import type {
  FilterAttributionDto,
  LfsDeliveryDto,
  LfsGateDto,
  LfsInstallPreviewDto,
  LfsPathStatusDto,
  LfsPlanDecisionDto,
  LfsRunOutcomeDto,
  LfsRunReportDto,
  LfsStatusDto,
} from '../api/types';

/** The three transfer verbs, named after the three plan commands. */
export type LfsVerb = 'fetch' | 'pull' | 'push';

/** What one toolbar verb button should do when clicked. */
export type VerbButtonState =
  /** Run a plan for this verb (the click opens the plan dialog). */
  | { kind: 'ready' }
  /** Nothing on disk matches this verb right now — disabled with that reason. */
  | { kind: 'nothingToRun' }
  /** Transfers are refused (gate blocked, or nothing trustworthy to show). */
  | { kind: 'blocked'; key: string }
  /** A command is already in flight for this repository. */
  | { kind: 'busy' };

/**
 * The engine's blocked verdict, projected for rendering.
 *
 * `blocked` is READ from the DTO, never re-derived from availability or
 * initialised — `domain::Gate::blocked` owns the severity order and a
 * second derivation in the renderer is the drift this forbids.
 */
export interface LfsGateView {
  blocked: boolean;
  /** Engine key beside `blocked` (e.g. `lfs.binary_missing`); null iff unblocked. */
  key: string | null;
}

export function gateView(gate: LfsGateDto): LfsGateView {
  return { blocked: gate.blocked != null, key: gate.blockedMessageKey ?? null };
}

/**
 * Does the empty row list honestly mean "no LFS files"?
 *
 * Only when the read itself succeeded AND the engine left the gate open. A
 * blocked gate over an empty list means "could not look / pointer-only view",
 * and a failed read means nothing at all (D32 — the pane keeps the stale rows
 * instead of either claim). This is the exact predicate the pane's empty state
 * is gated on, so the DESIGN's core lie — rendering "git-lfs not installed" as
 * "nothing to see here" — has a single point of enforcement.
 */
export function canClaimNoLfsFiles(status: LfsStatusDto | null, failed: boolean): boolean {
  if (failed || !status) return false;
  return status.paths.length === 0 && !gateView(status.gate).blocked;
}

/** The notice a `truncated` status/list owes the user, or null. */
export function truncatedNoticeKey(truncated: boolean | undefined): string | null {
  return truncated ? 'lfs.truncated' : null;
}

/**
 * Which of the three verb buttons is pressable right now.
 *
 * Gate first: with transfers refused, "select a file first" would send the user
 * off to do something that cannot help (the submodule pane's ordering lesson).
 * Busy second for the same reason. `nothingToRun` is computed from the ENGINE's
 * rows only — the panel does not re-implement the plan's eligibility rules, it
 * just declines to open a dialog when no row could possibly transfer.
 */
export function verbButtonState(
  verb: LfsVerb,
  options: {
    gate: LfsGateDto | null;
    /** Last successfully read rows; empty while nothing trustworthy is loaded. */
    rows: LfsPathStatusDto[];
    busy: boolean;
  },
): VerbButtonState {
  if (!options.gate) {
    // Nothing has been read successfully yet — the answer is unknown, and an
    // unknown answer must not look like an offer.
    return { kind: 'blocked', key: 'lfs.verbLoading' };
  }
  const gate = gateView(options.gate);
  if (gate.blocked) return { kind: 'blocked', key: gate.key ?? 'lfs.verbBlocked' };
  if (options.busy) return { kind: 'busy' };
  const rows = options.rows;
  let eligible: boolean;
  if (verb === 'push') {
    // Push moves cache objects the working tree does not have; a pointer whose
    // object is provably absent locally (`not_cached`) is exactly the pushable
    // row. `unknown` stays eligible — the engine's walk, not this predicate,
    // decides whether an unknown object exists.
    eligible = rows.some(
      (row) => row.kind === 'pointer_file' && row.object !== 'cached',
    );
  } else {
    // Fetch/pull act on tracked content: a pointer awaiting materialisation, a
    // malformed pointer the lane can refuse per-row, or anything not yet on disk.
    eligible = rows.some(
      (row) =>
        row.kind === 'pointer_file' ||
        row.kind === 'malformed_pointer' ||
        row.kind === 'absent',
    );
  }
  return eligible ? { kind: 'ready' } : { kind: 'nothingToRun' };
}

/** Which eligibility sentence a disabled `nothingToRun` button carries. */
export function nothingToRunKey(verb: LfsVerb): string {
  return verb === 'push' ? 'lfs.nothingToRunPush' : 'lfs.nothingToRunDownload';
}

/** Everything the install control needs to decide what — if anything — to show. */
export interface InstallControlView {
  /** `null` preview ⇒ the whole install action is HIDDEN (not disabled). */
  showButton: boolean;
  /** Offer `--force` (「覆盖钩子」)? Only when the engine's scan found foreign hooks. */
  showForceOption: boolean;
  /** Hooks `--force` would replace; empty unless `showForceOption`. */
  foreignHooks: string[];
  /** `core.hooksPath` escapes this working copy — the louder warning. */
  hooksPathOverride: boolean;
}

/**
 * The install decision from the two facts the panel is allowed to use: whether
 * the session answered a preview at all, and the preview's own
 * `forceAvailable`. Deriving force-ability from `foreignHooks.length` here would
 * work today and silently break the engine's gate the day the scan widens —
 * `forceAvailable` is the engine re-stating its evidence, so it is what we read.
 */
export function installControlView(
  preview: LfsInstallPreviewDto | null | undefined,
): InstallControlView {
  if (preview == null) {
    return {
      showButton: false,
      showForceOption: false,
      foreignHooks: [],
      hooksPathOverride: false,
    };
  }
  return {
    showButton: true,
    showForceOption: preview.forceAvailable,
    foreignHooks: preview.forceAvailable ? preview.foreignHooks : [],
    hooksPathOverride: preview.hooksPathOverride,
  };
}

/** Tone classes the run-report banner may carry; `neutral` is deliberately colourless. */
export type ReportTone = 'success' | 'warning' | 'error' | 'neutral';

export interface RunReportView {
  tone: ReportTone;
  /** Headline key for the report banner. */
  headlineKey: string;
  /** A dry run may paint green; a real run only with proven delivery. */
  allowSuccess: boolean;
  /** Whether to quote the checked/present/missing counts. */
  showCounts: boolean;
}

/**
 * How a finished `lfsRun` answer may be painted.
 *
 * The three-load-bearing cases:
 * - `partial` is NOT success — it means "some bytes moved, these did not", and
 *   a boolean would let a renderer tick it green; here it gets `warning`.
 * - `delivery: 'unverifiable'` on a complete run is neither success nor
 *   failure: the cache walk could not answer, so the banner is `neutral`.
 *   Reading "nothing is missing" out of an unreadable cache is the same lie as
 *   reading it out of rc 0.
 * - `dryRun` suppresses the delivery-based downgrade — a preview never
 *   transfers, so its delivery is unverifiable by construction and calling
 *   that a failure would be wrong in the other direction.
 */
export function runReportView(report: LfsRunReportDto): RunReportView {
  const outcome = report.outcome;
  if (outcome.type === 'failed') {
    return { tone: 'error', headlineKey: outcome.messageKey, allowSuccess: false, showCounts: true };
  }
  if (outcome.type === 'cancelled') {
    return { tone: 'neutral', headlineKey: 'lfs.reportCancelled', allowSuccess: false, showCounts: true };
  }
  if (outcome.type === 'partial') {
    return { tone: 'warning', headlineKey: 'lfs.reportPartial', allowSuccess: false, showCounts: true };
  }
  // Complete.
  if (report.dryRun) {
    return { tone: 'success', headlineKey: 'lfs.reportDryRun', allowSuccess: true, showCounts: true };
  }
  if (report.delivery === 'allPresent') {
    return { tone: 'success', headlineKey: 'lfs.reportComplete', allowSuccess: true, showCounts: true };
  }
  if (report.delivery === 'incomplete') {
    return { tone: 'warning', headlineKey: 'lfs.reportIncomplete', allowSuccess: false, showCounts: true };
  }
  return { tone: 'neutral', headlineKey: 'lfs.reportUnverifiable', allowSuccess: false, showCounts: true };
}

/** The missing-object rows a `partial` outcome carries (empty for the rest). */
export function partialMissing(outcome: LfsRunOutcomeDto): { path: string; oid: string }[] {
  return outcome.type === 'partial' ? outcome.missing : [];
}

/** The delivery verdict sentence key, or null when nothing should be said (dry runs). */
export function deliveryKey(
  delivery: LfsDeliveryDto,
  dryRun: boolean,
): string | null {
  if (dryRun) return null;
  if (delivery === 'allPresent') return 'lfs.deliveryAllPresent';
  if (delivery === 'incomplete') return 'lfs.deliveryIncomplete';
  return 'lfs.deliveryUnverifiable';
}

/**
 * Which entries the plan dialog lists when the engine flagged `truncated`.
 *
 * The engine already sent only the sorted first `MAX_PLAN_PATHS`; the cap that
 * matters here is that the panel must show *all* rows it was given and quote
 * the engine's truncation flag as an 「等 N 个」-style tail — it must never
 * slice further itself, and the "at least" quantifier in the tail copy is why
 * no N is computed here either (the DTO does not send one).
 */
export function planEntriesToShow(decision: LfsPlanDecisionDto): LfsPlanDecisionDto['entries'] {
  return decision.entries;
}

/**
 * Which download verb a selection implies (DESIGN D88(d): fetch and pull are
 * different sentences — one only fills the cache, the other overwrites files).
 * Purely a projection of the user's checkbox; nothing about the repository
 * leaks into it.
 */
export function downloadVerb(materialise: boolean): LfsVerb {
  return materialise ? 'pull' : 'fetch';
}

/* ------------------------------------------------- per-row attribution view */

/**
 * The rule word for each `FilterAttributionDto` tag — the panel-side vocabulary
 * for a bare engine tag, exhaustive for the same reason the pane's KIND_LABEL
 * table is: a new engine tag is a compile error here, never a blank hover.
 *
 * `unknown` and `unspecified` are separate entries on purpose (engine enum
 * docs at `core/src/domain/lfs_fetch.rs:812-849`): "no rule covers this path"
 * and "the rule answer could not be obtained or classified" are different
 * facts with different fixes, and the engine keeps them apart for exactly this
 * reason (`classify_filter_value`, `core/src/domain/lfs_fetch.rs:866`) — the
 * pane must not merge them back together.
 */
export const ATTRIBUTION_WORD: Record<FilterAttributionDto, string> = {
  lfs: 'lfs.attrRuleLfs',
  not_lfs: 'lfs.attrRuleNotLfs',
  unset: 'lfs.attrRuleUnset',
  unspecified: 'lfs.attrRuleUnspecified',
  unknown: 'lfs.attrRuleUnknown',
};

/** One visible attribution badge: its label, its tone class, its explainer. */
export interface AttributionBadge {
  key: string;
  klass: string;
  tooltipKey: string;
}

const RULE_CONFLICT_BADGE: AttributionBadge = {
  key: 'lfs.badgeRuleConflict',
  klass: 'is-rule-conflict',
  tooltipKey: 'lfs.attrConflictTip',
};

const RULE_UNREADABLE_BADGE: AttributionBadge = {
  key: 'lfs.badgeRuleUnclear',
  klass: 'is-rule-unknown',
  // Same sentence as the hover word: the badge and the hover say the one fact
  // ("the rule answer is unavailable"), and two keys for one fact is how two
  // copies drift apart.
  tooltipKey: 'lfs.attrRuleUnknown',
};

/** What the attribution column should do with one row. */
export interface RowAttributionView {
  /** A visible badge, or null when silence is the honest rendering. */
  badge: AttributionBadge | null;
  /** Hover word for the rule answer — set for every row, hover-only. */
  hoverKey: string;
}

/**
 * Project the row's `attribution` + `trackedByLfs` into render intent.
 *
 * The presentation choice, with its tradeoff: the column is EXPLANATORY and
 * normal rows must not get noisier, so a resolved verdict gets a hover word
 * only — no new badge on rows whose kind/object badges already tell the whole
 * story. The two states the engine could not resolve get a visible badge,
 * because they are exactly the cases where users fix the wrong thing:
 *
 * - `trackedByLfs` null/absent with an obtainable rule answer — the rules and
 *   the bytes/listing refuse to agree (truth table: `tracked_by_lfs`,
 *   `core/src/domain/lfs_fetch.rs:908`). Null is never rendered as "not an LFS
 *   file": `git lfs ls-files` answers the INDEX (DESIGN ledger note (a)), so an
 *   untracked file under `filter=lfs` is gauged from worktree bytes and can
 *   deny a rule that already exists — a quiet "not stored with LFS" here sends
 *   the user off to add a rule the repository already has. The badge names the
 *   disagreement and refuses to pick a side.
 * - `attribution: 'unknown'` — the engine could not ask, which is the absence
 *   of an answer and never means "no LFS". Its verdict is always absent too
 *   (unknown never joins), so the unaskable case is checked first and gets its
 *   own recessed word instead of the louder contradiction.
 *
 * Nothing here is operational: `verbButtonState` reads kind and object only,
 * and no attribution value is allowed to change transfer eligibility.
 */
export function rowAttributionView(row: LfsPathStatusDto): RowAttributionView {
  const hoverKey = ATTRIBUTION_WORD[row.attribution];
  if (row.attribution === 'unknown') return { badge: RULE_UNREADABLE_BADGE, hoverKey };
  // `== null` folds null AND absent: the DTO says both mean "the two sources
  // refused to settle it", and neither may default to false.
  if (row.trackedByLfs == null) return { badge: RULE_CONFLICT_BADGE, hoverKey };
  return { badge: null, hoverKey };
}
