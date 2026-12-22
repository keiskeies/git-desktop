/**
 * Third-party notices page (DESIGN.md 4.10 「发布生成第三方声明」), mounted as the
 * `licenses` tab of the settings dialog.
 *
 * Everything user-visible here is rendered from two sources and nothing else:
 * - `lib/thirdParty.ts` — validation, merge, grouping, headline cross-check; this file
 *   never re-derives a licence fact, never sorts with a locale-dependent comparator;
 * - `lib/licenseView.ts` — the flat row list the virtualiser walks (see there for the
 *   filter and grouping-over-merged rules).
 *
 * Bundling (the hard requirement): the two manifests (~478 KB combined) are pulled in
 * ONLY through the dynamic `import()` calls inside `load()` below — never at module
 * scope. Reaching this file at all already requires the lazy `SettingsDialog` chunk,
 * and this component is itself lazy-loaded from it, so the JSON ships in a chunk that
 * is fetched the first time the notices tab actually mounts. That is also why there is
 * a real loading state, not a theoretical one.
 *
 * Honesty rules this page implements (they are the product, not decoration):
 * - unknown licences lead with `unknownBanner` + its measured count, never hidden in
 *   the alphabetical bulk; their rows are marked and carry `siblingHint` when present;
 * - the headline strip renders DESIGN 4.10's cross-check with `expression-mismatch`
 *   (amber) and `absent` (red) as DIFFERENT tones — the statuses mean different bugs;
 * - the manifests carry NO licence text bodies (only declared file names, vendored
 *   paths and SPDX expressions), so the expansion shows exactly those and never
 *   fabricates licence prose;
 * - the font row is permanent manual copy: no lockfile manifest can vouch for it.
 */
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { Button, Input, Spin } from 'antd';
import { DownOutlined, RightOutlined, SearchOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { useVirtualizer } from '@tanstack/react-virtual';
import {
  categoryKey,
  FONT_ASSET_NOTE,
  headlineRows,
  mergeEntries,
  parseThirdPartyManifest,
  unknownView,
  UNKNOWN,
  type ThirdPartyEntry,
  type ThirdPartyManifest,
} from '../../lib/thirdParty';
import {
  flattenNoticeRows,
  groupMerged,
  HEADLINE_STATUS_KEYS,
  HEADLINE_STATUS_TONE,
  type NoticeRow,
} from '../../lib/licenseView';
import { DialogError } from '../common/DialogForm';

/**
 * One unexpanded row: `.ag-3p-row` fixes its height to `--ag-change-row-h` (24px, D240)
 * — deliberately the same rhythm as ChangeTree's rows so the tab does not change line
 * pitch when scrolled past. Expanded rows grow freely and are re-measured by the
 * virtualiser (`measureElement`), so this estimate only anchors unscrolled math.
 * Mirrors CHANGE_ROW_HEIGHT (components/commit/ChangeTree.tsx); keep the two equal.
 */
const ROW_HEIGHT = 24;

/**
 * Virtualise above 200 rows — the same threshold ChangeTree uses, and the reason is
 * identical: below it plain DOM rows are cheaper than virtualiser bookkeeping. The
 * unfiltered list is 727+ entries, so the default view always virtualises; the
 * threshold exists for filtered views, which shrink to a handful of rows.
 */
const VIRTUALIZE_AFTER = 200;

/** Overscan the same as ChangeTree: ~5 rows of scroll-ahead at 14 rows. */
const OVERSCAN = 14;

/**
 * Height reserved for an expanded row while it is still UNMEASURED. The expansion
 * renders at most three data lines for the current manifests (origin line, note
 * line(s), licence-file chips; measured max per origin: 2 notes on 3 entries, 0–4
 * chips on 488) at ~19px each plus padding. Exact height comes from
 * `measureElement` on the next frame; this number only has to be close enough that
 * the scrollbar does not lurch. 110 = 28 header + 4×19 lines + 6×3 padding + slop.
 */
const EXPANDED_ESTIMATE = 110;

type LoadState =
  | { phase: 'loading' }
  | { phase: 'error'; message: string }
  | { phase: 'ready'; rust: ThirdPartyManifest; node: ThirdPartyManifest };

/**
 * Load + validate both manifests. Module-level JSON import is the mistake this whole
 * file is designed against, hence `import()` here; the wildcard typing in
 * `src/data/manifests.d.ts` yields `unknown`, which `parseThirdPartyManifest` demands
 * anyway — a generator shape-drift surfaces as this Error, caught into `LoadState`.
 */
async function loadManifests(): Promise<{ rust: ThirdPartyManifest; node: ThirdPartyManifest }> {
  const [rustRaw, nodeRaw] = await Promise.all([
    import('../../data/third-party-rust.json'),
    import('../../data/third-party-node.json'),
  ]);
  return {
    rust: parseThirdPartyManifest(rustRaw.default, 'rust'),
    node: parseThirdPartyManifest(nodeRaw.default, 'node'),
  };
}

interface LoadedView {
  rows: NoticeRow[];
  unknownCount: number;
  headline: ReturnType<typeof headlineRows>;
  /** Lockfile provenance, shown verbatim at the foot of the page (data, not copy). */
  sources: { cargoLock: string; cargoLockPackages: number; packageLock: string; packageLockIncluded: number };
}

/** Per-origin technical facts (registry URL, checksum, provenance) as data lines. */
function OriginData({ origin }: { origin: ThirdPartyEntry }) {
  return (
    <div className="ag-3p-origin">
      <span className="ag-3p-eco">{origin.ecosystem}</span>
      <span className="ag-3p-spdx">{origin.spdx}</span>
      {origin.source ? <span className="ag-3p-meta">{origin.source}</span> : null}
      {origin.checksum ? <span className="ag-3p-meta">{origin.checksum}</span> : null}
      <span className="ag-3p-meta">{origin.provenance}</span>
    </div>
  );
}

export function ThirdPartyNotices() {
  const { t } = useTranslation();
  const [state, setState] = useState<LoadState>({ phase: 'loading' });
  // Bumping this re-runs the load effect; the Retry button is the only writer. A
  // failed fetch (or a parse Error) must be escapable without closing the dialog.
  const [attempt, setAttempt] = useState(0);
  const [query, setQuery] = useState('');
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());

  useEffect(() => {
    let cancelled = false;
    setState({ phase: 'loading' });
    loadManifests()
      .then((loaded) => {
        if (!cancelled) setState({ phase: 'ready', ...loaded });
      })
      .catch((error: unknown) => {
        // Validation errors carry the offending field path; surfacing the message is
        // the point — a stale/tampered manifest must not render as an empty list.
        if (!cancelled) setState({ phase: 'error', message: String((error as Error).message ?? error) });
      });
    return () => {
      cancelled = true;
    };
  }, [attempt]);

  const view = useMemo<LoadedView | null>(() => {
    if (state.phase !== 'ready') return null;
    const merged = mergeEntries(state.rust.entries, state.node.entries);
    return {
      rows: flattenNoticeRows(groupMerged(merged), query),
      // The count comes from raw entries (pre-merge), the same population unknownView
      // documents — a merged-away duplicate must not shrink the honesty number.
      unknownCount: unknownView([...state.rust.entries, ...state.node.entries]).length,
      headline: headlineRows(state.rust.entries, state.node.entries),
      sources: {
        cargoLock: state.rust.sources.cargoLock,
        cargoLockPackages: state.rust.sources.cargoLockPackages,
        packageLock: state.node.sources.packageLock,
        packageLockIncluded: state.node.sources.packageLockIncluded,
      },
    };
  }, [state, query]);

  const scrollRef = useRef<HTMLDivElement | null>(null);
  const rows = view?.rows ?? [];
  const virtualize = rows.length > VIRTUALIZE_AFTER;
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    // Expanded rows are taller; without this the absolute positions would overlap
    // them (ChangeTree never expands, so it can stay on the constant).
    estimateSize: (index) => (rows[index].kind === 'entry' && expanded.has(rows[index].id) ? EXPANDED_ESTIMATE : ROW_HEIGHT),
    overscan: OVERSCAN,
    enabled: virtualize,
    // Expanded rows change height; keying items by row id keeps measurement attached
    // to the row (not its index) when a filter changes the list around it.
    getItemKey: (index) => rows[index].id,
  });

  const toggle = useCallback((id: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
    // No manual invalidation call (virtual-core 3.14.32 has none): the re-render
    // re-applies the options, and because `estimateSize`/`getItemKey` below close
    // over `expanded` they are fresh closures, which rebuilds the measurements —
    // unmeasured rows immediately take the new estimate, and the mounted row is
    // corrected a frame later by `measureElement` off its ResizeObserver.
  }, []);

  const renderRow = (row: NoticeRow, style?: CSSProperties) => {
    if (row.kind === 'category') {
      const label = t(categoryKey(row.category), { defaultValue: row.category });
      return (
        <div className="ag-3p-cat" style={style} key={row.id}>
          <span className="ag-3p-cat-label">{label}</span>
          <span className="ag-3p-cat-count">
            {row.count === row.total ? row.total : `${row.count} / ${row.total}`}
          </span>
        </div>
      );
    }
    const open = expanded.has(row.id);
    const { merged } = row;
    // Row chip: the SPDX expression is data; the unknown sentinel is the one value
    // that MUST read in the user's language, so it borrows its translated group name.
    const chip = row.unknown ? t(categoryKey(UNKNOWN), { defaultValue: UNKNOWN }) : merged.origins[0].spdx;
    return (
      <div className={`ag-3p-row${row.unknown ? ' ag-3p-row-unknown' : ''}`} style={style} key={row.id}>
        <button
          type="button"
          className="ag-3p-toggle"
          aria-expanded={open}
          onClick={() => toggle(row.id)}
        >
          {open ? <DownOutlined /> : <RightOutlined />}
        </button>
        <span className="ag-3p-name">{merged.name}</span>
        <span className="ag-3p-version">{merged.version}</span>
        {merged.ecosystems.length > 1 ? <span className="ag-3p-eco">{merged.ecosystems.join(' + ')}</span> : null}
        <span className={`ag-3p-spdx${row.unknown ? ' ag-3p-spdx-unknown' : ''}`}>{chip}</span>
      </div>
    );
  };

  /** Expansion body: everything the manifest actually carries for this row. */
  const renderDetail = (row: Extract<NoticeRow, { kind: 'entry' }>) => {
    const { merged } = row;
    return (
      <div className="ag-3p-detail" key={`${row.id}-detail`}>
        <div className="ag-3p-detail-title">{t('licenses.licence')}</div>
        {merged.origins.map((origin, i) => (
          <div className="ag-3p-origin-block" key={`${row.id}-o${i}`}>
            <OriginData origin={origin} />
            {origin.noteKeys.map((key) => (
              // noteKeys are data-carried key NAMES; the fallback shows the key
              // itself, which is the i18n contract's documented failure signal.
              <div className="ag-3p-note" key={key}>
                {t(key, { defaultValue: key })}
              </div>
            ))}
            {origin.siblingHint ? (
              <div className="ag-3p-note">
                {t('licenses.siblingHint', { version: origin.siblingHint.version, spdx: origin.siblingHint.spdx })}
              </div>
            ) : null}
            {origin.licenseFiles.length > 0 ? (
              <div className="ag-3p-files">
                {origin.licenseFiles.map((f) => (
                  <span className="ag-3p-file" key={f}>
                    {f}
                  </span>
                ))}
              </div>
            ) : null}
            {(origin.vendoredLicences ?? []).map((v) => (
              <div className="ag-3p-vendored" key={v.path}>
                <span className="ag-3p-file">{v.path}</span>
                <span className="ag-3p-spdx">{v.spdx}</span>
              </div>
            ))}
          </div>
        ))}
      </div>
    );
  };

  if (state.phase === 'loading') {
    return (
      <div className="ag-3p-state" role="status">
        <Spin size="small" />
        <span>{t('common.loading')}</span>
      </div>
    );
  }
  if (state.phase === 'error') {
    return (
      <div className="ag-3p-state">
        <DialogError text={t('empty.error')} detail={state.message} />
        <Button size="small" onClick={() => setAttempt((a) => a + 1)}>
          {t('empty.retry')}
        </Button>
      </div>
    );
  }

  const loaded = view as LoadedView;
  // Zero-hit filter: a normal state (the manifests loaded — this query simply
  // matches nothing), kept mutually exclusive with `content` by construction —
  // zeroHits demands rows.length === 0 and content is non-null only above 0 rows,
  // while loading/error returned earlier, so exactly one of the four states renders.
  // The trim mirrors `entryMatches`: whitespace-only input matches every row, so it
  // is not a filter and must not be reported as one (and an empty-query zero-row
  // list would be a manifest data gap, not a "no match" — never claim that lie).
  const zeroHits = query.trim().length > 0 && loaded.rows.length === 0;
  const content = loaded.rows.length === 0 ? null : virtualize ? (
    <div className="ag-tree-virtual" style={{ height: virtualizer.getTotalSize() }}>
      {virtualizer.getVirtualItems().map((virtualRow) => {
        const row = rows[virtualRow.index];
        return (
          <div
            key={virtualRow.key}
            data-index={virtualRow.index}
            ref={virtualizer.measureElement}
            style={{ position: 'absolute', top: 0, left: 0, width: '100%', transform: `translateY(${virtualRow.start}px)` }}
          >
            {renderRow(row)}
            {row.kind === 'entry' && expanded.has(row.id) ? renderDetail(row) : null}
          </div>
        );
      })}
    </div>
  ) : (
    loaded.rows.map((row) => (
      <div key={row.id} className="ag-3p-static-row">
        {renderRow(row)}
        {row.kind === 'entry' && expanded.has(row.id) ? renderDetail(row) : null}
      </div>
    ))
  );

  return (
    <div className="ag-3p-panel">
      <div className="ag-field-sub">{t('licenses.subtitle')}</div>

      <div className="ag-3p-audit">
        <div className="ag-3p-audit-title">{t('licenses.headline.title')}</div>
        {loaded.headline.map((row) => (
          <div className="ag-3p-audit-row" key={`${row.probe.ecosystem}:${row.probe.name}`}>
            <span className="ag-3p-audit-label">{row.probe.design}</span>
            <span className="ag-3p-audit-spdx">{row.entry?.spdx ?? ''}</span>
            <span className={`ag-3p-audit-status ag-3p-tone-${HEADLINE_STATUS_TONE[row.status]}`}>
              {t(HEADLINE_STATUS_KEYS[row.status], { defaultValue: HEADLINE_STATUS_KEYS[row.status] })}
            </span>
          </div>
        ))}
        <div className="ag-3p-audit-row ag-3p-font">
          <span className="ag-3p-audit-label">{t(FONT_ASSET_NOTE, { defaultValue: FONT_ASSET_NOTE })}</span>
        </div>
      </div>

      {loaded.unknownCount > 0 ? (
        <div className="ag-3p-unknown" role="status">
          <div className="ag-3p-unknown-banner">{t('licenses.unknownBanner', { count: loaded.unknownCount })}</div>
          <div className="ag-3p-unknown-hint">{t('licenses.unknownHint')}</div>
        </div>
      ) : null}

      <Input
        size="small"
        allowClear
        prefix={<SearchOutlined />}
        placeholder={t('licenses.filterPlaceholder')}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
      />

      <div className="ag-3p-scroll" ref={scrollRef}>
        {zeroHits ? (
          <div className="ag-3p-state" role="status">{t('licenses.noResults')}</div>
        ) : (
          content
        )}
      </div>

      {/* Data-provenance footer: which lockfiles the list was derived from and how
          many packages they contributed — all manifest fields, zero new copy. */}
      <div className="ag-3p-foot">
        <span>{loaded.sources.cargoLock}</span>
        <span>{loaded.sources.cargoLockPackages}</span>
        <span>{loaded.sources.packageLock}</span>
        <span>{loaded.sources.packageLockIncluded}</span>
      </div>
    </div>
  );
}
