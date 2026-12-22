import { useEffect, useMemo, useState } from 'react';
import { App as AntApp, Button, Popover, Progress } from 'antd';
import { CodeOutlined, LoadingOutlined, ThunderboltOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type { JobDto } from '../../api/types';
import { api, isTauri } from '../../api/commands';
import { isActiveJob, useJobsStore } from '../../store/jobsStore';
import { copyTextSafe, formatDateTime } from '../../lib/format';
import {
  jobCommandText,
  jobOutputEmptyKey,
  jobOutputText,
  jobTraceMissingKey,
} from '../../lib/jobTraceCopy';
import { useOpenLog } from '../../lib/openLog';
import { item, openMenuForEvent } from '../common/ContextMenu';
import { JobTraceDialog } from '../jobs/JobTraceDialog';

const STATUS_KEY: Record<JobDto['status'], string> = {
  queued: 'jobs.queued',
  running: 'jobs.running',
  succeeded: 'jobs.succeeded',
  failed: 'jobs.failed',
  cancelled: 'jobs.cancelled',
};

/** Task center (DESIGN.md 2.9.8 / 4.12.3): jobs fed by `jobProgress` events. */
export function TaskCenter() {
  const { t, i18n } = useTranslation();
  const { message } = AntApp.useApp();
  const jobs = useJobsStore((state) => state.jobs);
  const loading = useJobsStore((state) => state.loading);
  const error = useJobsStore((state) => state.error);
  const loadJobs = useJobsStore((state) => state.loadJobs);
  const cancelJob = useJobsStore((state) => state.cancelJob);
  const [open, setOpen] = useState(false);
  // Job whose command log is open; `null` closes the dialog (DESIGN.md 4.12.8).
  const [traceJobId, setTraceJobId] = useState<number | null>(null);
  // Shared with the git console's 「Open Log File」 row: same action, same failure
  // copy, so the two surfaces cannot describe one failure two ways.
  const openLog = useOpenLog();

  /**
   * Row-level 「复制命令」 / 「复制输出」 (DESIGN.md 2.12.7 任务中心项). The click is
   * the request: fetching a trace for every visible row just to decide whether to
   * grey the entry out would fire one engine query per job on each popover open, for
   * an answer the reader only wants when they ask. So the entry is always enabled and
   * a refusal names the exact engine state instead (job dropped / no record / every
   * command silent). The copied text is whole engine fields — masked on the way into
   * the record (domain/trace.rs), never a UI-composed string — so a token-bearing URL
   * cannot reach the clipboard.
   */
  const copyFromTrace = async (jobId: number, field: 'command' | 'output') => {
    let text = '';
    try {
      const trace = await api.jobTrace(jobId);
      const missing = jobTraceMissingKey(trace);
      if (missing) {
        message.error(t(missing, { defaultValue: missing }));
        return;
      }
      if (field === 'output') {
        const empty = jobOutputEmptyKey(trace.lines);
        if (empty) {
          message.error(t(empty, { defaultValue: empty }));
          return;
        }
        text = jobOutputText(trace.lines, (key, options) => t(key, { ...options, defaultValue: key }));
      } else {
        text = jobCommandText(trace.lines);
      }
    } catch {
      message.error(t('console.traceFailed', { defaultValue: 'console.traceFailed' }));
      return;
    }
    if (await copyTextSafe(text)) message.success(t('context.copyOk'));
    else message.error(t('context.copyFailed'));
  };

  useEffect(() => {
    const show = () => setOpen(true);
    window.addEventListener('ag:open-task-center', show);
    return () => window.removeEventListener('ag:open-task-center', show);
  }, []);

  const list = useMemo(
    () =>
      Object.values(jobs).sort((a, b) =>
        a.startedAtMs === b.startedAtMs ? b.id - a.id : b.startedAtMs - a.startedAtMs,
      ),
    [jobs],
  );
  const active = list.some(isActiveJob);

  const content = (
    <div className="ag-task-list">
      {error ? <div className="ag-form-error">{t(error, { defaultValue: error })}</div> : null}
      {list.length === 0 ? (
        <div className="ag-task-empty">{loading ? t('jobs.loading') : t('jobs.empty')}</div>
      ) : (
        list.map((job) => (
          <div
            key={job.id}
            className="ag-task-row"
            onContextMenu={(event) =>
              // Row context menu (house pattern, DESIGN.md 2.12.7 任务中心项): the
              // trace viewer opens here and from the row's own icon button, because
              // a menu-only entry is undiscoverable.
              openMenuForEvent(event, [
                // First because it is the only entry that changes the job rather
                // than the reader's view of it, and because the spec lists it
                // first (:658). Conditional rather than disabled: a finished job
                // has nothing to cancel, and greying an always-inert row on every
                // history entry would train the reader to ignore the menu. The
                // row's own button stays for the same discoverability reason the
                // trace entry does.
                ...(job.cancellable && isActiveJob(job)
                  ? [
                      item({
                        id: 'cancel',
                        label: t('jobs.cancel'),
                        danger: true,
                        onSelect: () => void cancelJob(job.id),
                      }),
                    ]
                  : []),
                item({
                  id: 'show-trace',
                  label: t('console.traceMenu'),
                  // Park the popover behind the dialog: the trace is the wider view
                  // of the same row and two stacked panels answer one question twice.
                  onSelect: () => {
                    setOpen(false);
                    setTraceJobId(job.id);
                  },
                }),
                item({
                  id: 'copy-command',
                  label: t('context.copyCommand'),
                  onSelect: () => void copyFromTrace(job.id, 'command'),
                }),
                item({
                  id: 'copy-output',
                  label: t('console.copyOutput'),
                  onSelect: () => void copyFromTrace(job.id, 'output'),
                }),
                // The fourth row of :658, held back by D90 ③ until the app wrote a
                // log file at all — a row that opens nothing is a lie with an
                // affordance. It is per-row because that is where the reader is
                // standing when they ask, but the file it opens is the app's own
                // record rather than this job's trace (that distinction is
                // `console.traceMenu`'s job), which is why it is not nested under
                // the trace entry.
                item({
                  id: 'open-log',
                  label: t('context.openLog'),
                  disabled: !isTauri(),
                  hint: isTauri() ? undefined : t('context.openLogHint'),
                  onSelect: () => void openLog(),
                }),
              ])
            }
          >
            <div className="ag-task-header">
              <span className="ag-task-title">{t(job.titleKey, { defaultValue: job.titleKey })}</span>
              <span className={`ag-task-status is-${job.status}`}>
                {t(STATUS_KEY[job.status], { defaultValue: job.status })}
              </span>
            </div>
            {job.progress !== null ? (
              <Progress
                percent={Math.round(job.progress * 100)}
                size="small"
                showInfo={false}
                status={job.status === 'failed' ? 'exception' : active ? 'active' : 'normal'}
              />
            ) : null}
            <div className="ag-task-footer">
              <span className="ag-task-meta">
                {job.messageKey ? t(job.messageKey, { defaultValue: job.messageKey }) : job.kind}
                <span className="ag-task-time">{formatDateTime(job.startedAtMs / 1000, i18n.language)}</span>
              </span>
              <span className="ag-trace-entry">
                {/* The visible half of the trace entry (the other half is the row's
                    context menu) — menu-only entries are undiscoverable. */}
                <Button
                  size="small"
                  type="text"
                  icon={<CodeOutlined />}
                  title={t('console.traceMenu')}
                  aria-label={t('console.traceMenu')}
                  onClick={() => {
                    setOpen(false);
                    setTraceJobId(job.id);
                  }}
                />
                {job.cancellable && isActiveJob(job) ? (
                  <Button size="small" onClick={() => void cancelJob(job.id)}>
                    {t('jobs.cancel')}
                  </Button>
                ) : null}
              </span>
            </div>
          </div>
        ))
      )}
    </div>
  );

  return (
    <>
      <Popover
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          if (next) void loadJobs();
        }}
        trigger="click"
        placement="topRight"
        title={t('jobs.title')}
        content={content}
        styles={{ body: { padding: 0, width: 340 } }}
      >
        <button
          type="button"
          className={`ag-status-task ${active ? 'is-active' : ''}`}
          title={t('jobs.title')}
          aria-label={t('jobs.title')}
        >
          {active ? <LoadingOutlined spin /> : <ThunderboltOutlined />}
          <span>{active ? t('jobs.running') : t('jobs.idle')}</span>
        </button>
      </Popover>
      <JobTraceDialog jobId={traceJobId} onClose={() => setTraceJobId(null)} />
    </>
  );
}
