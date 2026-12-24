import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Input, Popover } from 'antd';
import { CalendarOutlined, FolderOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { useLogStore, normalizeFilterPath } from '../../store/logStore';
import { FilterChip } from './FilterChip';

/**
 * How many path chips one filter may hold.
 *
 * The engine answers a path filter by asking the diff lane whether each commit
 * touched anything under each path, so the cost per examined commit grows with
 * this count while the *useful* count stays tiny: a log filter that needs more
 * paths than fit on two rows of chips is really two questions, and the second
 * one belongs in a saved view rather than in the filter bar. The cap therefore
 * bounds the pathological case (a script or paste adding hundreds of paths, which
 * would make every page cost hundreds of prefix comparisons per commit) without
 * constraining a hand-built selection.
 */
const MAX_FILTER_PATHS = 24;

/**
 * Which filter a popover owns. The two were one `>` panel until D172; the
 * reference gives each its own button in the bar, and a button that has to be
 * opened to find out what it holds is not a filter — it is a drawer.
 */
export type MoreFilterSection = 'date' | 'paths';

/**
 * One filter panel of the 2.4.2 bar: the date range, or the path list.
 *
 * Splitting them (D172) is not cosmetic. A combined panel could only report
 * "2 filters active" on its button, so the bar never said *which* filter was
 * narrowing the list, and clearing meant clearing both. One section per button
 * lets the count sit on the filter it belongs to and each clear touch only its
 * own state.
 *
 * Both filters apply the moment they change rather than behind an OK button. They
 * are set through discrete controls (two date fields, chips added on Enter), so a
 * confirm step would only add a click to every single adjustment — and the log
 * beside the panel updates live, which is what tells the user whether the range
 * they just picked means what they meant.
 *
 * The date fields are native `<input type="date">` rather than a picker
 * component: the browser renders the field in the user's own calendar format and
 * accepts keyboard entry and arrow stepping for free, which a hand-rolled picker
 * would have to reimplement per locale.
 */
export function MoreFiltersPopover({ section }: { section: MoreFilterSection }) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const dateFrom = useLogStore((state) => state.dateFrom);
  const dateTo = useLogStore((state) => state.dateTo);
  const paths = useLogStore((state) => state.paths);
  const setDateFrom = useLogStore((state) => state.setDateFrom);
  const setDateTo = useLogStore((state) => state.setDateTo);
  const addPath = useLogStore((state) => state.addPath);
  const removePath = useLogStore((state) => state.removePath);
  const clearDates = useLogStore((state) => state.clearDates);
  const clearPaths = useLogStore((state) => state.clearPaths);

  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState('');

  const isDate = section === 'date';
  // One count per section. `1` for the date range however many ends are set: a
  // range is one filter, and "2" would invent a second one the user never chose.
  const activeCount = isDate ? (dateFrom || dateTo ? 1 : 0) : paths.length;
  const invertedRange = Boolean(dateFrom && dateTo && dateTo < dateFrom);

  // A rejected add keeps the text so the typo can be fixed in place; anything the
  // field cannot turn into a path clears, since the chip beside it is the state of
  // record once one exists.
  const commitDraft = () => {
    if (!draft.trim()) return;
    const cleaned = normalizeFilterPath(draft);
    if (cleaned === '') {
      // Normalizes away (`/`, `\`): the engine reads that as "no path selected",
      // so there is nothing to add and nothing to warn about.
      setDraft('');
      return;
    }
    if (cleaned === null) {
      // Rejected before the request goes out: the engine answers the same input
      // with `log.invalid_path`, and an error pinned to the toolbar is much harder
      // to connect to one field in a popover that has already closed.
      message.warning(t('log.moreFiltersPathInvalid'));
      return;
    }
    if (paths.length >= MAX_FILTER_PATHS) {
      message.warning(t('log.moreFiltersPathLimit', { count: MAX_FILTER_PATHS }));
      return;
    }
    addPath(cleaned);
    setDraft('');
  };

  useEffect(() => {
    if (!open) setDraft('');
  }, [open]);

  const dateGroup = (
    <div className="ag-more-filters-group">
      <div className="ag-more-filters-label">{t('log.moreFiltersDate')}</div>
      <div className="ag-more-filters-dates">
        <input
          type="date"
          className="ag-more-filters-date"
          value={dateFrom ?? ''}
          max={dateTo ?? undefined}
          aria-label={t('log.moreFiltersDateFrom')}
          onChange={(event) => setDateFrom(event.target.value || null)}
        />
        <span className="ag-more-filters-dash">–</span>
        <input
          type="date"
          className="ag-more-filters-date"
          value={dateTo ?? ''}
          min={dateFrom ?? undefined}
          aria-label={t('log.moreFiltersDateTo')}
          onChange={(event) => setDateTo(event.target.value || null)}
        />
      </div>
      <div className="ag-more-filters-hint">
        {invertedRange ? (
          <span className="ag-more-filters-warn">{t('log.moreFiltersInverted')}</span>
        ) : (
          t('log.moreFiltersDateHint')
        )}
      </div>
    </div>
  );

  const pathsGroup = (
    <div className="ag-more-filters-group">
      <div className="ag-more-filters-label">{t('log.moreFiltersPaths')}</div>
      {/* 弹层里的输入框跟同一面板的 date / chip / clear 一样走 32 档。
          AntD 的 small 是 26、default 是 28——两者都不属于「工具条密集区」的
          28，所以这里用 large（controlHeightLG 已在 antdTheme 钉到 32）。 */}
      <Input
        size="large"
        className="ag-more-filters-path"
        placeholder={t('log.moreFiltersPathPlaceholder')}
        value={draft}
        spellCheck={false}
        onChange={(event) => setDraft(event.target.value)}
        onPressEnter={commitDraft}
        onBlur={commitDraft}
      />
      {paths.length > 0 ? (
        <div className="ag-more-filters-chips">
          {paths.map((path) => (
            <button
              key={path}
              type="button"
              className="ag-more-filters-chip"
              title={t('log.moreFiltersPathRemove')}
              onClick={() => removePath(path)}
            >
              <span className="ag-more-filters-chip-text">{path}</span>
              <span className="ag-more-filters-chip-x">✕</span>
            </button>
          ))}
        </div>
      ) : null}
      <div className="ag-more-filters-hint">{t('log.moreFiltersPathHint')}</div>
    </div>
  );

  const content = (
    <div className="ag-more-filters">
      {isDate ? dateGroup : pathsGroup}
      {activeCount > 0 ? (
        <button
          type="button"
          className="ag-more-filters-clear"
          onClick={isDate ? clearDates : clearPaths}
        >
          {t(isDate ? 'log.moreFiltersClearDate' : 'log.moreFiltersClearPaths')}
        </button>
      ) : null}
    </div>
  );

  const title = useMemo(() => {
    // The panel heading names the *range* (`moreFiltersDate` = "Date range", two
    // fields), the chip names the filter ("Date"). Two names on purpose: a chip
    // that reads "Date range" would describe a shape the collapsed control does
    // not have.
    const label = t(isDate ? 'log.moreFiltersDate' : 'log.moreFiltersPaths');
    if (activeCount === 0) return label;
    return `${label} · ${t('log.moreFiltersActive', { count: activeCount })}`;
  }, [activeCount, isDate, t]);

  const chipLabel = t(isDate ? 'log.filterDate' : 'log.moreFiltersPaths');

  /**
   * What the chip prints instead of a count (D177).
   *
   * A date range has a shape and the chip can say it: both ends as `from – to`,
   * one end as 「自 …」/「至 …」 — the two words are the difference between "everything
   * after this day" and "everything before it", which a bare day number leaves the
   * reader to guess. Paths name the first one and count the rest, and the tooltip
   * carries the whole list.
   */
  const chipValue = useMemo(() => {
    if (activeCount === 0) return null;
    if (isDate) {
      if (dateFrom && dateTo) return `${dateFrom} – ${dateTo}`;
      if (dateFrom) return t('log.filterSince', { date: dateFrom });
      return t('log.filterUntil', { date: dateTo });
    }
    const [first, ...rest] = paths;
    if (!first) return null;
    return rest.length > 0 ? `${first} +${rest.length}` : first;
  }, [activeCount, isDate, dateFrom, dateTo, paths, t]);

  const chipTitle = useMemo(() => {
    if (activeCount === 0) return title;
    return isDate ? title : [paths.join('\n'), title].join('\n');
  }, [activeCount, isDate, paths, title]);

  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      trigger="click"
      placement="bottomLeft"
      content={content}
      title={title}
    >
      {/* The chip's own × clears the filter and must not also open the panel:
          `FilterChip` stops that click from reaching this trigger. */}
      <span>
        <FilterChip
          icon={isDate ? <CalendarOutlined /> : <FolderOutlined />}
          label={chipLabel}
          value={chipValue}
          title={chipTitle}
          clearLabel={t(isDate ? 'log.moreFiltersClearDate' : 'log.moreFiltersClearPaths')}
          expanded={open}
          onOpen={() => setOpen(true)}
          onClear={isDate ? clearDates : clearPaths}
        />
      </span>
    </Popover>
  );
}
