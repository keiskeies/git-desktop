import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { App as AntApp, Button, Modal, Spin, Tag } from 'antd';
import { EllipsisOutlined, ReloadOutlined } from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import { api } from '../../api/commands';
import type { JobTraceDto, JobTraceLineDto } from '../../api/types';
import { copyTextSafe, formatBytes, formatDuration } from '../../lib/format';
import { messageKeyOf } from '../../lib/repoOps';
import { item, openMenuForAnchor, openMenuForEvent, type MenuEntry } from '../common/ContextMenu';
import { EmptyState, IconButton } from '../common/Ui';

export interface JobTraceDialogProps {
  /** Job whose trace to show; `null` keeps the dialog closed. */
  jobId: number | null;
  onClose: () => void;
}

/**
 * The engine logs a tracing warn for commands over 200ms (DESIGN.md 4.12.8
 * 「慢命令 >200ms 记 warn」). The pane marks the same threshold so "why was this
 * slow" and "what did the warn line say" point at the same set of rows — a
 * different number here would be a second, drifting truth.
 */
const SLOW_WARN_MS = 200;

/**
 * Same 720px the Git Console dialog requests (GitConsoleDialog.tsx:180): the
 * trace is the same console reading surface on the same contract clause
 * (DESIGN.md 4.12.8), so the two panes must not open at two widths.
 */
const DIALOG_WIDTH = 720;

/**
 * Per-spawn transcript of one background job (DESIGN.md 4.12.8 「Git 控制台记录
 * 所有 shell 调用（参数数组、耗时、退出码、脱敏输出）」/ D90).
 *
 * Refresh posture: the trace refetches on every open (the effect keys on
 * `jobId`, and closing parks it at `null`, so reopening the *same* job refetches
 * too) and on the explicit Reload click. There is deliberately no timer: the
 * trace only grows while the job is running, DESIGN.md fixes no polling interval,
 * and any cadence constant chosen here would be an underived number — the user
 * watching a live job presses Reload instead.
 *
 * Nothing here composes a copy string from engine fields plus anything the user
 * typed, and there is no "show raw" toggle: the argv and output are masked
 * engine-side on write (domain/trace.rs "masking happens on the way in"), so the
 * UI only ever forwards whole engine fields to the clipboard.
 */
export function JobTraceDialog({ jobId, onClose }: JobTraceDialogProps) {
  const { t, i18n } = useTranslation();
  const { message } = AntApp.useApp();
  const [trace, setTrace] = useState<JobTraceDto | null>(null);
  const [errorKey, setErrorKey] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [nonce, setNonce] = useState(0);
  // Guards against a slow answer for a previous job/refresh landing after a
  // newer one (the dialog is reusable across rows without unmounting).
  const requestRef = useRef(0);

  const load = useCallback(async (id: number) => {
    const request = ++requestRef.current;
    setLoading(true);
    setErrorKey(null);
    try {
      const result = await api.jobTrace(id);
      if (request !== requestRef.current) return;
      setTrace(result);
    } catch (failure) {
      if (request !== requestRef.current) return;
      setErrorKey(messageKeyOf(failure));
    } finally {
      if (request === requestRef.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (jobId === null) return;
    setTrace(null);
    setErrorKey(null);
    void load(jobId);
  }, [jobId, nonce, load]);

  const reload = () => {
    if (jobId !== null) setNonce((value) => value + 1);
  };

  const copyLine = async (text: string) => {
    const ok = await copyTextSafe(text);
    if (ok) message.success(t('context.copyOk'));
    else message.error(t('context.copyFailed'));
  };

  /**
   * Rows copy the engine's own fields, one whole field per action: 「复制命令」
   * pastes `commandLine` verbatim (never a re-quoted `args` — the engine ships
   * both shapes precisely so quoting stays single-sourced, core/src/api/trace.rs
   * module doc), 「复制输出」 pastes `output` verbatim. `truncated: true` lines get
   * no extra decoration because the engine's marker sentence is already inside
   * `output` (types.ts JobTraceLineDto doc).
   */
  const lineEntries = (line: JobTraceLineDto): MenuEntry[] => {
    const outputEmpty = line.output.length === 0;
    return [
      item({
        id: 'copy-command',
        label: t('context.copyCommand'),
        onSelect: () => void copyLine(line.commandLine),
      }),
      item({
        id: 'copy-output',
        label: t('console.copyOutput'),
        disabled: outputEmpty,
        hint: outputEmpty ? t('console.outputEmpty') : undefined,
        onSelect: () => void copyLine(line.output),
      }),
    ];
  };

  // One Reload affordance, reused in the toolbar and in every EmptyState's action
  // slot — a failed or stale answer must stay one click away from a retry.
  const reloadButton = (
    <Button size="small" icon={<ReloadOutlined spin={loading} />} disabled={jobId === null || loading} onClick={reload}>
      {t('console.traceReload')}
    </Button>
  );

  let body: ReactNode = null;
  if (loading && trace === null) {
    body = (
      <div className="ag-dialog-loading">
        <Spin size="small" /> <span>{t('console.loading')}</span>
      </div>
    );
  } else if (errorKey) {
    body = (
      <EmptyState
        title={t('console.traceFailed')}
        hint={t(errorKey, { defaultValue: errorKey })}
        action={reloadButton}
      />
    );
  } else if (trace === null) {
    body = null;
  } else if (trace.unknownJob) {
    // State 1: the id left job retention. The hint says why the answer changed
    // since the dialog opened, because a Refresh here usually answers worse, not better.
    body = (
      <EmptyState
        title={t('console.traceUnknown')}
        hint={t('console.traceUnknownHint')}
        action={reloadButton}
      />
    );
  } else if (!trace.traceAvailable) {
    // State 2: tracked but nothing recorded/collected — never "ran no commands".
    body = (
      <EmptyState
        title={t('console.traceUnavailable')}
        hint={t('console.traceUnavailableHint')}
        action={reloadButton}
      />
    );
  } else if (trace.lines.length === 0) {
    // State 3: tracing on, and the job genuinely recorded nothing.
    body = <EmptyState title={t('console.traceEmpty')} hint={t('console.traceEmptyHint')} action={reloadButton} />;
  } else {
    // Two independent shortfalls, two sentences (`commandsTotal` is every command the engine
    // recorded; `lines` is what survived). The panel quotes the total in either case — that is
    // the number the engine's push counter produces, and it is the one a support conversation
    // needs — and the sentence below the count says which cap produced the gap, because one of
    // them is fixed by Reload and the other is not.
    const short = trace.lines.length !== trace.commandsTotal;
    body = (
      <>
        <div className="ag-trace-count">
          {short
            ? t('console.traceCountTruncated', { total: trace.commandsTotal, shown: trace.lines.length })
            : t('console.traceCount', { total: trace.commandsTotal })}
        </div>
        <div className="ag-trace-why" aria-live="polite">
          {trace.linesRetentionCapped ? (
            <div>
              {t('console.traceWhyRetention', {
                bytes: formatBytes(trace.capacityBytes, i18n.language),
              })}
            </div>
          ) : null}
          {trace.linesTruncated ? <div>{t('console.traceWhyMessage')}</div> : null}
        </div>
        <div className="ag-trace-list" role="list" aria-label={t('console.traceTitle', { id: trace.jobId })}>
          {trace.lines.map((line, position) => {
            // The engine's own line number. `lines` is the newest contiguous suffix of
            // `commandsTotal` recorded commands (types.ts JobTraceDto doc), so the visible rows
            // renumber from `commandsTotal - lines.length`, never from 1 — a user quoting
            // "line 3" to support means line 3 of the whole record.
            const number = trace.commandsTotal - trace.lines.length + position + 1;
            return (
              <div
                key={number}
                className="ag-trace-row"
                role="listitem"
                onContextMenu={(event) => openMenuForEvent(event, lineEntries(line))}
              >
                <div className="ag-trace-row-head">
                  <span className="ag-trace-num">#{number}</span>
                  <span className="ag-trace-program">{line.program}</span>
                  <span className="ag-trace-duration">
                    {/* One formatter for every duration the app shows (lib/format): the
                        trace and the Git console print the same `durationMs` from the
                        same spawn clock, so a row here and a console entry there for one
                        child process must read identically. */}
                    {formatDuration(line.durationMs, i18n.language)}
                    {line.durationMs > SLOW_WARN_MS ? <span className="ag-trace-slow">{t('console.traceSlow')}</span> : null}
                  </span>
                  {line.exitCode === null ? (
                    <Tag>{t('console.traceStopped')}</Tag>
                  ) : (
                    <Tag color={line.exitCode === 0 ? 'green' : 'red'}>
                      {t('console.traceExit', { code: line.exitCode })}
                    </Tag>
                  )}
                  <IconButton
                    title={t('console.traceLineMenu')}
                    icon={<EllipsisOutlined />}
                    onClick={(event) => openMenuForAnchor(event.currentTarget, lineEntries(line))}
                  />
                </div>
                {line.args.length > 0 ? (
                  <div className="ag-trace-args" aria-label={t('console.traceArgs')}>
                    {line.args.map((arg, index) => (
                      <span key={index} className="ag-trace-arg" title={arg}>
                        {arg}
                      </span>
                    ))}
                  </div>
                ) : null}
                {line.output.length > 0 ? (
                  <pre className="ag-trace-output">{line.output}</pre>
                ) : (
                  // An empty output is its own fact — `git status` legitimately
                  // prints nothing — rendered as a sentence, not a blank gap.
                  <div className="ag-trace-nooutput">{t('console.traceNoOutput')}</div>
                )}
              </div>
            );
          })}
        </div>
      </>
    );
  }

  return (
    <Modal
      open={jobId !== null}
      title={t('console.traceTitle', { id: jobId ?? '' })}
      onCancel={onClose}
      footer={null}
      width={DIALOG_WIDTH}
      destroyOnHidden
      className="ag-console-dialog"
    >
      <div className="ag-trace-toolbar">
        <span className="ag-trace-note">{t('console.traceNote')}</span>
        {reloadButton}
      </div>
      {body}
    </Modal>
  );
}
