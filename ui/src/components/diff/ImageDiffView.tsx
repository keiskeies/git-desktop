import { useEffect, useMemo, useRef, useState } from 'react';
import { App as AntApp, Button, Radio, Slider, Spin, Tooltip } from 'antd';
import { MinusOutlined, PlusOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { DiffBaseDto, ImageFormat, ImagePairInfoDto } from '../../api/types';
import { api, isTauri, toApiError } from '../../api/commands';
import {
  fetchImagePair,
  imageByteScope,
  isImagePairAbandoned,
  maxZoom,
  wipeAvailable,
  type ImageObjectUrlFactory,
  type ImagePairOutcome,
} from '../../lib/imageDiff';
import { formatSize } from '../../lib/diffLayout';
import { useExternalEditor } from '../../lib/openEditor';
import { EmptyState, IconButton } from '../common/Ui';

type CompareMode = 'side' | 'wipe' | 'fade';

export interface ImageDiffViewProps {
  repoId: string;
  path: string;
  tab: {
    kind: 'worktree' | 'staged' | 'commit' | 'stash';
    commitId?: string;
    stashId?: string;
    untracked?: boolean;
  };
  /** Header metadata of the pair (engine-parsed; the caption's only source). */
  pair: ImagePairInfoDto;
  /**
   * The baseline the engine reported for this answer (`FileDiffDto.base`);
   * only the worktree scope consults it — every other kind names its own
   * revisions, and a worktree tab re-aimed away from HEAD must pin the bytes
   * the engine actually compared, not HEAD's.
   */
  base?: DiffBaseDto | null;
  /** Bumped by DiffArea on `ag:diff-refresh`, so a refresh re-reads the bytes. */
  refreshNonce: number;
  /** Test seam for ObjectURL bookkeeping; the browser default is used live. */
  urls?: ImageObjectUrlFactory;
}

/**
 * The image viewer (imagediff plan S3/S4): one effect owns one pair of
 * ObjectURLs and revokes them exactly once — on unmount and whenever the
 * displayed-pair identity changes (both live in `deps`), so no leaked URL pins
 * a decoded image for the webview's lifetime. A superseded fetch can neither
 * paint nor mint (the session strands it), so a fast tab switch can never show
 * the previous file's bytes.
 */
export function ImageDiffView({ repoId, path, tab, pair, base, refreshNonce, urls }: ImageDiffViewProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const openExternal = useExternalEditor();
  const scope = useMemo(() => imageByteScope(tab, base), [tab, base?.baseline.type, base?.resolvedOid]);
  // Identity of the displayed pair, in `deps` verbatim. Only the kinds
  // carrying a revision hold one, so undefined means exactly "no rev to pin"
  // (the engine's per-side default in imageByteScope).
  const baseRev = scope?.baseRev;
  const worktreeRev = scope?.worktreeRev;
  const [urlsState, setUrlsState] = useState<ImagePairOutcome | null>(null);
  // Refusals keep their `ApiError.context` next to the message key: this card is
  // the whole surface for an image refusal (unlike the failure dialog, whose
  // numbers hide behind a details toggle), and "too large to preview" without the
  // measured size and the cap is a sentence the user cannot act on.
  const [error, setError] = useState<{ key: string; detail?: string } | null>(null);
  const [loading, setLoading] = useState(true);
  const [mode, setMode] = useState<CompareMode>('side');
  const [sliderPct, setSliderPct] = useState(50);
  const [zoomPct, setZoomPct] = useState(100);
  const [paneWidth, setPaneWidth] = useState(0);
  const stackRef = useRef<HTMLDivElement>(null);
  // Bumped once per fetch-effect run: the only way to disqualify an already
  // resolved session's queued handler, since dispose() cannot un-resolve a
  // settled promise and strand it instead.
  const fetchSeq = useRef(0);
  const canWipe = wipeAvailable(pair);

  // Fit-to-width needs the pane's real width to derive the zoom bound;
  // window.innerWidth is the pre-measure fallback for environments without
  // ResizeObserver (the node test harness), not a magic pane size.
  useEffect(() => {
    const el = stackRef.current;
    if (!el || typeof ResizeObserver === 'undefined') {
      setPaneWidth(window.innerWidth || 0);
      return;
    }
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width ?? 0;
      setPaneWidth((prev) => (prev === width ? prev : width));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!isTauri()) {
      setLoading(false);
      setError({ key: 'diff.notTauri' });
      return;
    }
    if (!scope) {
      // Tab content no revspec resolves to (index, untracked stash): say so
      // rather than fetch another scope's bytes under this scope's title.
      setLoading(false);
      setError({ key: 'diff.imageScopeUnsupported' });
      return;
    }
    setLoading(true);
    setError(null);
    const token = (fetchSeq.current += 1);
    const fetchSide = (side: 'base' | 'worktree') =>
      api.repoImageBytes(repoId, path, side, side === 'base' ? baseRev : worktreeRev);
    const session = fetchImagePair({
      fetchSide,
      formats: { base: pair.base.format, worktree: pair.worktree.format },
      urls,
    });
    void session.promise.then(
      (outcome) => {
        // A session disposed after its promise settled still resolves (a
        // settled promise cannot be re-rejected), and its URLs are already
        // revoked — the token, not the strand, is what keeps it unpainted.
        if (fetchSeq.current !== token) return;
        setUrlsState(outcome);
        setLoading(false);
      },
      (promiseError: unknown) => {
        if (fetchSeq.current !== token) return;
        // A strand from this effect's own cleanup: the pair was superseded,
        // and painting or re-setting error for it would speak for dead state.
        if (isImagePairAbandoned(promiseError)) return;
        const apiError = toApiError(promiseError);
        setError({
          key: apiError.messageKey,
          ...(apiError.context ? { detail: apiError.context } : {}),
        });
        setLoading(false);
      },
    );
    return () => {
      // The only revoker for this pair; also strands the promise above.
      session.dispose();
      setUrlsState(null);
    };
  }, [
    repoId,
    path,
    baseRev,
    worktreeRev,
    scope,
    // A re-aim at another baseline can leave baseRev/worktreeRev structurally
    // unchanged (rebased HEAD, same-shaped revspec), so the reported identity
    // itself is a dep and the pair refetches whatever the scope recomputes to.
    base?.baseline.type,
    base?.resolvedOid,
    refreshNonce,
    urls,
    pair.base.format,
    pair.worktree.format,
  ]);

  // A new file has no viewing posture to keep.
  useEffect(() => {
    setMode('side');
    setSliderPct(50);
    setZoomPct(100);
  }, [repoId, path, baseRev, worktreeRev, base?.baseline.type, base?.resolvedOid, refreshNonce]);

  const onReveal = () => {
    void api
      .repoReveal(repoId, path)
      .then(() => undefined)
      .catch(() => {
        void message.error(t('diff.revealFailed'));
      });
  };

  if (loading) {
    return (
      <div className="ag-diff-loading">
        <Spin />
        <span>{t('diff.imageLoading')}</span>
      </div>
    );
  }

  if (error || !urlsState) {
    return (
      <EmptyState
        title={t('diff.imageLoadFailed')}
        hint={
          error ? (
            <>
              <div>{t(error.key, { defaultValue: error.key })}</div>
              {/* The engine's own measurement, verbatim: `path: measured / cap
                  unit`. Deliberately un-translated — it is data, and the
                  failure dialog prints the same field the same way. */}
              {error.detail ? <div className="ag-image-error-detail">{error.detail}</div> : null}
            </>
          ) : (
            t('diff.imageDecodeFailed')
          )
        }
        action={
          <span className="ag-diff-notice-actions">
            <Button onClick={onReveal}>{t('context.reveal')}</Button>
            {/* Same worktree-path resolver as the binary notice: an untracked
                stash file has nothing on disk for an editor to open. */}
            <Button
              disabled={tab.kind === 'stash' && tab.untracked === true}
              title={tab.kind === 'stash' && tab.untracked === true ? t('diff.openFileMissing') : undefined}
              onClick={() => openExternal(repoId, path)}
            >
              {t('context.openEditor')}
            </Button>
          </span>
        }
      />
    );
  }

  const caption = (label: string, format: ImageFormat, width: number, height: number, bytes: number) => (
    <div className="ag-image-caption">
      {label}: {t(IMAGE_FORMAT_KEYS[format])} · {width}×{height} · {formatSize(bytes)}
    </div>
  );
  // The engine admitted both sides, so a side that failed to decode cannot
  // have arrived silently — surface it instead of showing half a comparison.
  const onImgError = () => setError({ key: 'diff.imageDecodeFailed' });

  const zoom = clampPct(zoomPct) / 100;
  // Both panes' zoom is one width percentage: 100% is fit-to-width, and the
  // wrapper (not the img) carries it so side-by-side panes scale identically.
  const widthStyle = { width: `${(zoom * 100).toFixed(2)}%` };
  const zoomMax = Math.round(maxZoom(pair.base.width, paneWidth) * 100);
  const stepZoom = (delta: number) => setZoomPct((value) => clampZoom(value + delta, zoomMax));
  const dimsDifferTooltip = canWipe ? undefined : t('diff.imageCompareDimsDiffer');

  return (
    <div className="ag-image-diff" ref={stackRef}>
      <div className="ag-image-toolbar">
        {/* antd paints no tooltip on a disabled option, so the S4 explanation
            rides a Tooltip on a span wrapper (antd's own disabled-control idiom). */}
        <Radio.Group size="small" optionType="button" value={mode} onChange={(event) => setMode(event.target.value as CompareMode)}>
          <Radio.Button value="side">{t('diff.imageModeSide')}</Radio.Button>
          <Tooltip title={dimsDifferTooltip}>
            <span>
              <Radio.Button value="wipe" disabled={!canWipe}>
                {t('diff.imageModeWipe')}
              </Radio.Button>
            </span>
          </Tooltip>
          <Tooltip title={dimsDifferTooltip}>
            <span>
              <Radio.Button value="fade" disabled={!canWipe}>
                {t('diff.imageModeFade')}
              </Radio.Button>
            </span>
          </Tooltip>
        </Radio.Group>
        <span className="ag-image-zoom">
          <IconButton title={t('diff.imageZoomOut')} icon={<MinusOutlined />} onClick={() => stepZoom(-25)} />
          <Slider
            className="ag-image-zoom-slider"
            min={100}
            max={zoomMax}
            step={5}
            value={clampZoom(zoomPct, zoomMax)}
            onChange={setZoomPct}
            marks={{ 0: '100%', 100: `${zoomMax}%` }}
            included={false}
            tooltip={{ formatter: (value) => `${value ?? 100}%` }}
          />
          <IconButton title={t('diff.imageZoomIn')} icon={<PlusOutlined />} onClick={() => stepZoom(25)} />
          <span className="ag-image-zoom-value">{Math.round(clampZoom(zoomPct, zoomMax))}%</span>
        </span>
      </div>
      {mode === 'wipe' && canWipe ? (
        <div className="ag-image-stage">
          <div className="ag-image-pane">
            {caption(t('diff.contextRight'), pair.worktree.format, pair.worktree.width, pair.worktree.height, pair.worktree.bytes)}
            <div className="ag-image-stack" style={widthStyle}>
              <img className="ag-image-img" src={urlsState.worktree} alt="" onError={onImgError} />
              <img
                className="ag-image-img is-top"
                src={urlsState.base}
                alt=""
                onError={onImgError}
                style={{ clipPath: `inset(0 ${(100 - clampPct(sliderPct)).toFixed(2)}% 0 0)` }}
              />
            </div>
          </div>
          {/* Wipe handle position is a 0..100 % of the image, not a zoom %. */}
          <Slider className="ag-image-slider" min={0} max={100} value={clampPct(sliderPct)} onChange={setSliderPct} tooltip={{ open: false }} />
        </div>
      ) : mode === 'fade' && canWipe ? (
        <div className="ag-image-stage">
          <div className="ag-image-pane">
            {caption(`${t('diff.contextLeft')} → ${t('diff.contextRight')}`, pair.worktree.format, pair.worktree.width, pair.worktree.height, pair.worktree.bytes)}
            <div className="ag-image-stack" style={widthStyle}>
              <img className="ag-image-img" src={urlsState.worktree} alt="" onError={onImgError} />
              <img
                className="ag-image-img is-top"
                src={urlsState.base}
                alt=""
                onError={onImgError}
                style={{ opacity: (100 - clampPct(sliderPct)) / 100 }}
              />
            </div>
          </div>
          <Slider className="ag-image-slider" min={0} max={100} value={clampPct(sliderPct)} onChange={setSliderPct} tooltip={{ open: false }} />
        </div>
      ) : (
        <div className="ag-image-side">
          <div className="ag-image-pane">
            {caption(t('diff.contextLeft'), pair.base.format, pair.base.width, pair.base.height, pair.base.bytes)}
            <div className="ag-image-stack" style={widthStyle}>
              <img className="ag-image-img" src={urlsState.base} alt="" onError={onImgError} />
            </div>
          </div>
          <div className="ag-image-pane">
            {caption(t('diff.contextRight'), pair.worktree.format, pair.worktree.width, pair.worktree.height, pair.worktree.bytes)}
            <div className="ag-image-stack" style={widthStyle}>
              <img className="ag-image-img" src={urlsState.worktree} alt="" onError={onImgError} />
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

/** Literal t() keys per format: check-i18n.mjs only proves keys it can see as literals. */
const IMAGE_FORMAT_KEYS: Record<ImageFormat, 'diff.imageFormatPng' | 'diff.imageFormatGif' | 'diff.imageFormatJpeg' | 'diff.imageFormatWebp'> = {
  png: 'diff.imageFormatPng',
  gif: 'diff.imageFormatGif',
  jpeg: 'diff.imageFormatJpeg',
  webp: 'diff.imageFormatWebp',
};

/** Slider values arrive as number|null at the API edge; state stays a plain number. */
function clampPct(value: number): number {
  return Math.min(100, Math.max(0, value));
}

/** Zoom never leaves [fit, 1:1] — see lib/imageDiff.ts maxZoom for the bound. */
function clampZoom(value: number, zoomMax: number): number {
  return Math.min(Math.max(100, zoomMax), Math.max(100, value));
}
