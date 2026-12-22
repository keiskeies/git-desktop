import { useCallback, useEffect, useRef, useState } from 'react';
import { Button, Modal, Spin, Tooltip } from 'antd';
import { useTranslation } from 'react-i18next';
import type {
  BlockPreviewDto,
  ConflictClassDto,
  ConflictNotAppliedDto,
  ConflictResolutionDto,
  ConflictScanCandidateDto,
  ConflictScanDto,
  ConflictScanFileDto,
  ConflictScanRefusalDto,
  ConflictScanSkippedDto,
  ConflictSkipAudienceDto,
  ConflictSkipReasonDto,
  RepoCommand,
} from '../../api/types';
import { api, isTauri } from '../../api/commands';
import { useUiStore } from '../../store/uiStore';
import { messageKeyOf } from '../../lib/repoOps';
import { DialogError } from '../common/DialogForm';
import { EmptyState } from '../common/Ui';

/**
 * Batch conflict scan panel (DESIGN.md 2.11.4 登记项 ⑥「Resolve All Simple
 * Conflicts」). The product position is the whole design: this panel **lists
 * candidates, previews them, and applies none**. Adopting a candidate is a
 * deliberate hand-off to the per-file editor (`editConflicts`/`saveResolution`
 * stay the only write lane), and every header number comes from the engine's
 * `totals` rather than from the possibly truncated `files` array, so the panel
 * can never be read as "N changes were made".
 *
 * The exported pure functions (`runBatchScan`, `batchScanHeadline`,
 * `batchScanEmpty`, `refusalToken`, `skipToken`, …) exist so the
 * honesty properties above are unit-testable without a DOM; the component is
 * their only other caller.
 */

/** A piece of screen copy plus the values it interpolates; translated at render. */
export interface CopyToken {
  key: string;
  params?: Record<string, string | number>;
}

/** The whole-repository scan command: no `scopePaths` key at all (全仓). */
export function batchScanCommand(repoId: string): Extract<RepoCommand, { type: 'conflictScanBatch' }> {
  return { type: 'conflictScanBatch', repoId };
}

/**
 * The panel's *only* dispatch: the read command. Kept behind one injectable
 * seam so a test can prove the scan flow fires exactly this command and no
 * write command, and so the component never hand-builds the union twice.
 * The cast is structural, not a gap filler: the seam widens to `RepoCommand`
 * so a test can spy on *which* command the panel picks, and once the argument
 * is the whole union `api.dispatch`'s generic collapses to the union of every
 * command's answer. The mirror row itself exists (`RepoCommandResult`
 * `conflictScanBatch`), which is what keeps `ConflictScanDto` honest — the
 * check for that is `npm run check-bindings`, not this signature.
 */
export async function runBatchScan(
  repoId: string,
  dispatch: (command: RepoCommand) => Promise<unknown>,
): Promise<ConflictScanDto> {
  return (await dispatch(batchScanCommand(repoId))) as ConflictScanDto;
}

/** Exhaustive by construction: adding an engine arm breaks the `Record`. */
const NOT_APPLIED_KEYS: Record<ConflictNotAppliedDto, string> = {
  sealed: 'conflict.batchScanSeal',
};

/**
 * Panel copy for the refusal arms the panel itself explains. `damaged` and
 * `read_failed` are excluded on purpose — those arms carry the engine's own
 * message key — and `refusalToken`'s `never` guard below is what proves the
 * exclusion still covers exactly those two.
 */
const REFUSAL_KEYS: Record<Exclude<ConflictScanRefusalDto['type'], 'damaged' | 'read_failed'>, string> = {
  not_text: 'conflict.batchScanRefuseNotText',
  not_utf8: 'conflict.batchScanRefuseNotUtf8',
  lone_cr: 'conflict.batchScanRefuseLoneCr',
  too_large: 'conflict.batchScanRefuseTooLarge',
  not_file: 'conflict.batchScanRefuseNotFile',
  missing: 'conflict.batchScanRefuseMissing',
};

const SKIP_REASON_KEYS: Record<Exclude<ConflictSkipReasonDto['type'], 'decided_by_batch_lane'>, string> = {
  conflicting: 'conflict.batchScanSkipConflicting',
  without_base: 'conflict.batchScanSkipWithoutBase',
  oracle_refusal: 'conflict.batchScanSkipOracle',
};

/**
 * `decided_by_batch_lane` gets one key per side instead of interpolating the
 * raw engine enum: a translated sentence must not carry a bare `ours`/`theirs`
 * token that would leak English into another locale.
 */
const DECIDED_KEYS: Record<'ours' | 'theirs', string> = {
  ours: 'conflict.batchScanSkipDecidedOurs',
  theirs: 'conflict.batchScanSkipDecidedTheirs',
};

const CLASS_KEYS: Record<ConflictClassDto['type'], { label: string; hint: string }> = {
  non_conflicting: {
    label: 'conflict.classNonConflictingOurs',
    hint: 'conflict.classHintNonConflictingOurs',
  },
  simple_both_sides: { label: 'conflict.classSimple', hint: 'conflict.classHintSimple' },
  conflicting: { label: 'conflict.classConflicting', hint: 'conflict.classHintConflicting' },
  indeterminate_without_base: {
    label: 'conflict.classIndeterminate',
    hint: 'conflict.classHintIndeterminate',
  },
};

/**
 * Per-row audience label (tooltip on a skipped row). Deliberately count-free:
 * the row states *whose* call it is, the tally line states how many.
 */
const AUDIENCE_KEYS: Record<ConflictSkipAudienceDto, string> = {
  human: 'conflict.batchScanAudienceHuman',
  batch_button: 'conflict.batchScanAudienceBatch',
  refused: 'conflict.batchScanAudienceRefused',
};

/** Empty-state tally per audience; carries `{{count}}`. */
const TALLY_KEYS: Record<ConflictSkipAudienceDto, string> = {
  human: 'conflict.batchScanTallyHuman',
  batch_button: 'conflict.batchScanTallyBatch',
  refused: 'conflict.batchScanTallyRefused',
};

/**
 * Badge per engine class — the same table the editor row uses. For a
 * `non_conflicting` block the badge reads per side: the engine's `take` names
 * the side its evidence points at, so the label names the *other* one as the
 * untouched one (mirrors ConflictEditorDialog's row rendering verbatim).
 */
export function classBadge(block: ConflictClassDto): { label: string; hint: string } {
  if (block.type === 'non_conflicting' && block.take === 'ours') {
    return { label: 'conflict.classNonConflictingTheirs', hint: 'conflict.classHintNonConflictingTheirs' };
  }
  return CLASS_KEYS[block.type];
}

const RESOLUTION_KEYS: Record<ConflictResolutionDto, string> = {
  left: 'conflict.acceptLeft',
  right: 'conflict.acceptRight',
  both: 'conflict.acceptBoth',
  // Unreachable for candidates (the engine proposes a take for every one);
  // the arm exists so a widened union renders an honest line instead of a
  // stale "Accept Left" on a block the engine no longer proposes.
  unresolved: 'conflict.batchScanResolutionUnresolved',
};

/** Why one unreadable file has no rows. Engine-keyed arms pass the engine's key. */
export function refusalToken(reason: ConflictScanRefusalDto): CopyToken {
  switch (reason.type) {
    case 'too_large':
      return { key: REFUSAL_KEYS.too_large, params: { size: reason.size } };
    case 'damaged':
    case 'read_failed':
      // The engine already localized these two (its parse/read verdict), so
      // the panel passes its message key through instead of minting a second
      // sentence for the same fact.
      return { key: reason.messageKey };
    default: {
      // Exhaustive: a new refusal arm reaches here as `never` and fails the
      // assignment until the table above (or this switch) names it.
      const local: Exclude<ConflictScanRefusalDto['type'], 'damaged' | 'read_failed'> = reason.type;
      return { key: REFUSAL_KEYS[local] };
    }
  }
}

export function skipToken(reason: ConflictSkipReasonDto): CopyToken {
  // `decided_by_batch_lane` names the side the editor's one-click batch lane
  // already took. The side rides in the key choice, not an interpolation: a
  // bare `ours`/`theirs` token would leak English into every other locale.
  if (reason.type === 'decided_by_batch_lane') {
    return { key: DECIDED_KEYS[reason.take] };
  }
  return { key: SKIP_REASON_KEYS[reason.type] };
}

export function audienceToken(audience: ConflictSkipAudienceDto): CopyToken {
  return { key: AUDIENCE_KEYS[audience] };
}

export function tallyToken(audience: ConflictSkipAudienceDto, count: number): CopyToken {
  return { key: TALLY_KEYS[audience], params: { count } };
}

export function resolutionToken(resolution: ConflictResolutionDto): CopyToken {
  return { key: RESOLUTION_KEYS[resolution] };
}

export interface BatchScanHeadline {
  seal: CopyToken;
  summary: CopyToken;
  /** Present exactly when the covered set was cut to the engine's file cap. */
  truncated?: CopyToken;
}

/**
 * Header copy. Every number is the engine's tally; the truncation line names
 * the cap via `files.length` (the covered count — the panel shows the number
 * it can vouch for) alongside the engine's full conflicted total.
 */
export function batchScanHeadline(scan: ConflictScanDto): BatchScanHeadline {
  const headline: BatchScanHeadline = {
    seal: { key: NOT_APPLIED_KEYS[scan.notApplied] },
    summary: {
      key: 'conflict.batchScanSummary',
      params: {
        candidates: scan.totals.candidateBlocks,
        files: scan.totals.filesWithCandidates,
        skipped: scan.totals.skippedBlocks,
      },
    },
  };
  if (scan.filesTruncated) {
    headline.truncated = {
      key: 'conflict.batchScanTruncated',
      params: { max: scan.files.length, total: scan.conflictedFilesTotal },
    };
  }
  return headline;
}

/** Line-count note for one preview: never `resolved.length` as the total. */
export function previewToken(preview: BlockPreviewDto): CopyToken {
  if (preview.previewTruncated) {
    return {
      key: 'conflict.batchScanPreviewTruncated',
      params: { max: preview.resolved.length, total: preview.resolvedLines },
    };
  }
  return { key: 'conflict.batchScanLines', params: { before: preview.beforeLines, after: preview.afterLines } };
}

export type BatchScanEmpty =
  | { kind: 'none' }
  | { kind: 'allSkipped'; audiences: CopyToken[] }
  | { kind: 'allUnreadable' }
  | null;

const AUDIENCE_ORDER: ConflictSkipAudienceDto[] = ['human', 'batch_button', 'refused'];

/**
 * Honest empty-state classification: "nothing was skipped and everything is a
 * candidate" vs "no conflicts at all" vs "everything skipped (and by whom)"
 * vs "nothing could be read" are four different sentences. Bucket counts come
 * from the scanned `files` rows because the engine's audience projection
 * exists for exactly this display grouping; the *header* numbers stay on
 * `totals` (`batchScanHeadline`).
 */
export function batchScanEmpty(scan: ConflictScanDto): BatchScanEmpty {
  if (scan.totals.candidateBlocks > 0) return null;
  if (scan.conflictedFilesTotal === 0 && scan.files.length === 0) return { kind: 'none' };
  if (scan.totals.filesScanned === 0 && scan.totals.filesUnreadable > 0) return { kind: 'allUnreadable' };
  const counts = new Map<ConflictSkipAudienceDto, number>();
  for (const file of scan.files) {
    if (file.type !== 'scanned') continue;
    for (const skipped of file.skipped) {
      counts.set(skipped.audience, (counts.get(skipped.audience) ?? 0) + 1);
    }
  }
  const audiences = AUDIENCE_ORDER.filter((audience) => (counts.get(audience) ?? 0) > 0).map((audience) =>
    tallyToken(audience, counts.get(audience) as number),
  );
  return { kind: 'allSkipped', audiences };
}

/** Region chip: `[start, end)` 0-based line indices → human 1-based inclusive. */
export function regionToken(scan: { region: { start: number; end: number } }): CopyToken {
  return { key: 'conflict.batchScanRegion', params: { start: scan.region.start + 1, end: scan.region.end } };
}

export interface BatchScanDialogProps {
  open: boolean;
  repoId: string | null;
  onClose: () => void;
}

export function BatchScanDialog({ open, repoId, onClose }: BatchScanDialogProps) {
  const { t } = useTranslation();
  const copy = useCallback((token: CopyToken) => t(token.key, { ...token.params, defaultValue: token.key }), [t]);
  const openDialog = useUiStore((state) => state.openDialog);

  const [loading, setLoading] = useState(false);
  const [scan, setScan] = useState<ConflictScanDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const seqRef = useRef(0);

  const scanOnce = useCallback(() => {
    if (!repoId) return;
    if (!isTauri()) {
      setError(t('diff.notTauri'));
      return;
    }
    const seq = ++seqRef.current;
    setLoading(true);
    setError(null);
    setScan(null);
    setExpanded(new Set());
    void (async () => {
      try {
        const answer = await runBatchScan(repoId, (command) => api.dispatch(command));
        if (seqRef.current === seq) setScan(answer);
      } catch (failure) {
        if (seqRef.current === seq) setError(t(messageKeyOf(failure), { defaultValue: messageKeyOf(failure) }));
      } finally {
        if (seqRef.current === seq) setLoading(false);
      }
    })();
  }, [repoId, t]);

  useEffect(() => {
    if (open) scanOnce();
  }, [open, scanOnce]);

  const toggle = (id: string) =>
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const renderCandidate = (path: string, candidate: ConflictScanCandidateDto) => {
    const id = `${path}#${candidate.region.block}`;
    const isOpen = expanded.has(id);
    const badge = classBadge(candidate.class);
    // The scan read one file as a snapshot; the editor re-parses live, so the
    // hand-off carries only the path and the region is shown as reference.
    // Closing this panel keeps "where am I" to one dialog: the editor is where
    // the actual decision happens, and both open at once would let a stale
    // candidate preview sit over freshly edited text.
    const handOff = () => {
      openDialog({ kind: 'conflict', path });
      onClose();
    };
    return (
      <li key={id} className="ag-batch-row">
        <span className="ag-batch-tag">
          {/* Engine's block number, not a render index: the editor's rows are
              numbered from the same parse, so the two dialogs name the same
              block with the same number. */}
          {t('conflict.batchScanCandidateTag', { index: candidate.region.block + 1 })}
        </span>
        <span className="ag-batch-region">{copy(regionToken(candidate))}</span>
        <span className="ag-batch-class" title={t(badge.hint)}>
          {t(badge.label)}
        </span>
        <span className="ag-batch-resolution">{copy(resolutionToken(candidate.resolution))}</span>
        <span className="ag-toolbar-spacer" />
        <Button size="small" aria-expanded={isOpen} onClick={() => toggle(id)}>
          {isOpen ? t('conflict.batchScanHidePreview') : t('conflict.batchScanShowPreview')}
        </Button>
        <Button size="small" type="primary" onClick={handOff}>
          {t('conflict.batchScanOpenEditor')}
        </Button>
        {isOpen ? renderPreview(candidate.preview) : null}
      </li>
    );
  };

  const renderPreview = (preview: BlockPreviewDto) => (
    <div className="ag-batch-preview-wrap">
      {preview.damaged ? (
        <div className="ag-batch-preview-damaged" role="note">
          {t(preview.damaged, { defaultValue: preview.damaged })}
        </div>
      ) : null}
      <ol className="ag-batch-preview" aria-label={t('conflict.batchScanPreviewAria')}>
        {preview.resolved.map((line, index) => (
          <li key={index} className="ag-batch-preview-line">
            {line === '' ? ' ' : line}
          </li>
        ))}
      </ol>
      <div className="ag-batch-preview-note">{copy(previewToken(preview))}</div>
    </div>
  );

  const renderFile = (file: ConflictScanFileDto) => {
    if (file.type === 'unreadable') {
      return (
        <li key={file.path} className="ag-batch-file is-unreadable">
          <span className="ag-batch-file-path" title={file.path}>
            {file.path}
          </span>
          <span className="ag-batch-refusal">{copy(refusalToken(file.reason))}</span>
        </li>
      );
    }
    return (
      <li key={file.path} className="ag-batch-file">
        <div className="ag-batch-file-head">
          <span className="ag-batch-file-path" title={file.path}>
            {file.path}
          </span>
          {file.skipped.length > 0 ? (
            <span className="ag-batch-meta">
              {t('conflict.batchScanSkippedCount', { count: file.skipped.length })}
            </span>
          ) : null}
        </div>
        <ul className="ag-batch-rows" role="list" aria-label={t('conflict.blocks')}>
          {file.candidates.map((candidate) => renderCandidate(file.path, candidate))}
          {file.skipped.map((skipped: ConflictScanSkippedDto) => {
            const badge = classBadge(skipped.class);
            return (
              <li key={`${file.path}#${skipped.region.block}`} className="ag-batch-row is-skipped">
                <span className="ag-batch-tag">
                  {t('conflict.batchScanSkippedTag', { index: skipped.region.block + 1 })}
                </span>
                <span className="ag-batch-region">{copy(regionToken(skipped))}</span>
                <span className="ag-batch-class" title={t(badge.hint)}>
                  {t(badge.label)}
                </span>
                <Tooltip title={copy(audienceToken(skipped.audience))}>
                  <span className="ag-batch-reason">{copy(skipToken(skipped.reason))}</span>
                </Tooltip>
              </li>
            );
          })}
        </ul>
      </li>
    );
  };

  const headline = scan ? batchScanHeadline(scan) : null;
  const empty = scan ? batchScanEmpty(scan) : null;

  return (
    <Modal
      open={open}
      onCancel={onClose}
      width="100%"
      style={{ maxWidth: 'var(--ag-threepane-modal-max)' }}
      className="ag-conflict-modal"
      destroyOnHidden
      title={t('conflict.batchScanTitle')}
      footer={
        <div className="ag-conflict-footer">
          <span className="ag-toolbar-spacer" />
          <Button onClick={onClose}>{t('context.cancel')}</Button>
          <Button type="primary" loading={loading} disabled={!repoId} onClick={scanOnce}>
            {t('conflict.batchScanRescan')}
          </Button>
        </div>
      }
    >
      {loading ? (
        <div className="ag-conflict-loading">
          <Spin size="small" /> <span>{t('diff.loading')}</span>
        </div>
      ) : error ? (
        <DialogError text={error} />
      ) : scan && headline ? (
        <div className="ag-batch-body">
          {/* The seal sits above everything and is the first sentence read; it
              is copy-driven, never a derived "applied" state. */}
          <div className="ag-batch-seal" role="note">
            {copy(headline.seal)}
          </div>
          <div className="ag-batch-summary">{copy(headline.summary)}</div>
          {headline.truncated ? <div className="ag-batch-meta">{copy(headline.truncated)}</div> : null}
          {empty ? (
            <EmptyState
              title={t(
                empty.kind === 'none'
                  ? 'conflict.batchScanEmptyNone'
                  : empty.kind === 'allUnreadable'
                    ? 'conflict.batchScanEmptyUnreadable'
                    : 'conflict.batchScanEmptySkipped',
              )}
              hint={
                empty.kind === 'allSkipped' ? (
                  <span className="ag-batch-audiences">
                    {empty.audiences.map((token) => (
                      <span key={token.key}>{copy(token)}</span>
                    ))}
                  </span>
                ) : undefined
              }
            />
          ) : null}
          <ul className="ag-batch-files" role="list" aria-label={t('conflict.batchScanListAria')}>
            {scan.files.map((file) => renderFile(file))}
          </ul>
        </div>
      ) : null}
    </Modal>
  );
}
