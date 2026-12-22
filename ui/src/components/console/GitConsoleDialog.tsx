import { useEffect, useMemo, useRef, useState } from 'react';
import { Button, Input, Modal, Select, Tag, Typography, type InputRef } from 'antd';
import { useTranslation } from 'react-i18next';
import { api, isTauri } from '../../api/commands';
import { useAppStore } from '../../store/appStore';
import { copyTextSafe, formatDuration } from '../../lib/format';
import { messageKeyOf } from '../../lib/repoOps';
import { useOpenLog } from '../../lib/openLog';
import { consoleHasContent, consoleOutputText } from '../../lib/consoleOutput';
import {
  DRAFT_INDEX,
  INITIAL_RECALL,
  recallAfterRun,
  recallSequence,
  recallStep,
  type RecallState,
  type RecallStep,
} from '../../lib/consoleRecall';
import { item, openMenuForEvent, type MenuEntry } from '../common/ContextMenu';
import type { ConsoleResultDto } from '../../api/types';

export interface GitConsoleDialogProps {
  open: boolean;
  onClose: () => void;
}

/** Splits a typed command line into an argument array (quotes respected, no
 * shell operators). The backend never invokes a shell. */
export function splitConsoleArgs(input: string): string[] {
  const args: string[] = [];
  const pattern = /"([^"]*)"|'([^']*)'|(\S+)/g;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(input)) !== null) {
    args.push(match[1] ?? match[2] ?? match[3] ?? '');
  }
  return args.filter((arg) => arg.length > 0);
}

/**
 * In-session console history cap. The dropdown shows one line per entry and the
 * ↑/↓ recall walks it linearly (over `recallSequence`, so repeats cost one
 * press); 30 is ~2 pane-heights of dropdown (DESIGN.md 2.12.7 lists no contract
 * cap), enough for one working session — the dialog component stays mounted
 * (`destroyOnHidden` unmounts its *contents*, not its state), so this list is the
 * record until the app exits.
 */
const HISTORY_LIMIT = 30;

export function GitConsoleDialog({ open, onClose }: GitConsoleDialogProps) {
  const { t, i18n } = useTranslation();
  const repoId = useAppStore((state) => state.activeRepoId);
  const [command, setCommand] = useState('git status --short');
  const [history, setHistory] = useState<ConsoleResultDto[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [recall, setRecall] = useState<RecallState>(INITIAL_RECALL);
  const inputRef = useRef<InputRef | null>(null);
  const openLogFile = useOpenLog();

  // One array feeds the ↑/↓ walk *and* the dropdown, so a `#n` label and the n-th
  // ↑ always mean the same run. Consecutive repeats collapse (see recallSequence).
  const sequence = useMemo(() => recallSequence(history.map((entry) => entry.command)), [history]);

  useEffect(() => {
    if (!open) return;
    setError(null);
    setBusy(false);
    setRecall(INITIAL_RECALL);
    window.setTimeout(() => inputRef.current?.focus(), 50);
  }, [open]);

  const run = async () => {
    if (!repoId || busy) return;
    const args = splitConsoleArgs(command);
    if (args.length === 0) {
      setError(t('console.empty'));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const result = await api.dispatch({ type: 'gitConsole', repoId, args });
      setHistory((current) => [result, ...current].slice(0, HISTORY_LIMIT));
      // The line stays in the input (re-running with one edit is the common case),
      // so the walk restarts at the draft with this command as its draft: the run
      // just recorded is now the newest entry, and ↑ from here reproduces it.
      setRecall(recallAfterRun(command));
      // The console can mutate refs/index; keep the workspace consistent.
      const snapshot = await api.repoRefresh(repoId);
      useAppStore.getState().applySnapshot(snapshot);
      window.dispatchEvent(new CustomEvent('ag:log-refresh'));
      window.dispatchEvent(new CustomEvent('ag:diff-refresh'));
    } catch (failure) {
      // The walk is left alone: a rejected dispatch did not run, and the user is
      // usually mid-edit of the line that caused it.
      const key = messageKeyOf(failure);
      setError(t(key, { defaultValue: key }));
    } finally {
      setBusy(false);
    }
  };

  const stepRecall = (step: RecallStep) => {
    const outcome = recallStep(recall, step, sequence, command);
    if (!outcome.moved) return;
    setRecall({ index: outcome.index, draft: outcome.draft });
    setCommand(outcome.command);
  };

  /**
   * Which dropdown row corresponds to the input. During a walk it is the walk's
   * own position; at the draft it is the newest run whose command the input now
   * equals — so picking, recalling and typing all light up the same row, and the
   * box never claims a row the input has since been edited away from.
   */
  const selectedSequenceIndex =
    recall.index !== DRAFT_INDEX ? recall.index : sequence.indexOf(command);

  const pickFromHistory = (index: number) => {
    const picked = sequence[index];
    if (picked === undefined) return;
    setCommand(picked);
    // Leaving the draft captures the current line, exactly as ↑ does, so the
    // abandoned text stays one ↓ away instead of disappearing.
    setRecall({ index, draft: recall.index === DRAFT_INDEX ? command : recall.draft });
  };

  const clearPane = () => {
    setHistory([]);
    setError(null);
    // The typed line survives on purpose: it is what the user is editing, not output.
    setRecall(INITIAL_RECALL);
  };

  /**
   * Console context menu (DESIGN.md 2.12.7 「Copy Command；Copy Output；Clear；
   * Open Log File」). The row the pointer is on is the copy target; clicking the
   * pane's padding falls back to the newest run, which sits at the top.
   *
   * "Open Log File" reveals the diagnostic log (`api.settingsOpenLog`), which is
   * a different thing from this pane: the pane shows the stdout/stderr of the git
   * runs this dialog started, while the file shows the app's own record — the
   * dispatch span of every command, the slow-command warnings, and the library
   * lines from git2/gix that never reach a run's stderr. When a run fails here
   * and the reason is not in its own output, the file is where the rest is.
   *
   * The row needs a backend to ask, so it is disabled in the browser shell like
   * every other filesystem surface here. Inside the app it is always live: the
   * log starts in the first lines of `main` and the command creates the folder if
   * nothing has been written, so there is no "no log yet" state to represent and
   * inventing one would be padding (D47).
   */
  const outputMenu = (event: React.MouseEvent<HTMLDivElement>) => {
    // Newest-first ordering matches the pane; entries carry their data index so a
    // right-click on an old row copies *that* run, not the newest one.
    const cell = (event.target as HTMLElement).closest<HTMLElement>('[data-console-index]');
    const targeted = cell ? history[Number(cell.dataset.consoleIndex)] ?? null : history[0] ?? null;
    const outputEmpty = targeted === null || (targeted.stdout.length === 0 && targeted.stderr.length === 0);
    const entries: MenuEntry[] = [
      item({
        id: 'copy-command',
        label: t('context.copyCommand'),
        disabled: targeted === null,
        hint: targeted === null ? t('console.noRuns') : undefined,
        onSelect: () => targeted && void copyTextSafe(targeted.command),
      }),
      item({
        id: 'copy-output',
        label: t('console.copyOutput'),
        disabled: outputEmpty,
        hint: outputEmpty ? (targeted === null ? t('console.noRuns') : t('console.outputEmpty')) : undefined,
        onSelect: () => targeted && void copyTextSafe(consoleOutputText(targeted, t)),
      }),
      item({
        id: 'clear',
        label: t('console.clear'),
        disabled: !consoleHasContent(history.length, error !== null),
        hint: consoleHasContent(history.length, error !== null) ? undefined : t('console.clearNothing'),
        onSelect: clearPane,
      }),
      item({
        id: 'open-log-file',
        label: t('console.openLogFile'),
        disabled: !isTauri(),
        // The same sentence as the disabled state in the task center: the reason
        // is identical (there is no backend to ask for a path), and a second
        // copy of it would drift the first time one is reworded.
        hint: isTauri() ? undefined : t('context.openLogHint'),
        onSelect: () => void openLogFile(),
      }),
    ];
    openMenuForEvent(event, entries);
  };

  return (
    <Modal
      open={open}
      title={t('console.title')}
      onCancel={onClose}
      footer={null}
      width={720}
      destroyOnHidden
      className="ag-console-dialog"
    >
      {/* One token step between the three controls. Comfortable density renders the
          8px it always rendered; compact renders 4px, which is the behaviour every
          converted gap in the stylesheets already has — the toolbar following
          density is the gain, and the reason this is a token and not `gap: 8`. */}
      <div style={{ display: 'flex', gap: 'var(--ag-space-2)', alignItems: 'center' }}>
        {/* Options are keyed by sequence position, not by command text: repeating a
            run is normal in a console, and a command-valued select would highlight
            every row that repeats (and could not tell the user which one they
            picked). The `#n` numbers are the sequence's own indices, so they match
            the ↑ count exactly. */}
        <Select
          size="small"
          value={selectedSequenceIndex >= 0 ? selectedSequenceIndex : undefined}
          placeholder={t('console.history')}
          style={{ width: 220 }}
          options={sequence.map((value, index) => ({
            value: index,
            label: `#${index + 1} ${value}`,
          }))}
          onChange={pickFromHistory}
          showSearch={false}
        />
        <Input
          ref={inputRef}
          value={command}
          onChange={(event) => setCommand(event.target.value)}
          onPressEnter={() => void run()}
          onKeyDown={(event) => {
            if (event.key === 'ArrowUp') {
              event.preventDefault();
              stepRecall('older');
            } else if (event.key === 'ArrowDown') {
              event.preventDefault();
              stepRecall('newer');
            }
          }}
          placeholder={t('console.placeholder')}
          spellCheck={false}
        />
        <Button type="primary" loading={busy} onClick={() => void run()}>
          {t('console.run')}
        </Button>
      </div>
      <Typography.Paragraph type="secondary" style={{ marginTop: 'var(--ag-space-2)', marginBottom: 'var(--ag-space-2)' }}>
        {t('console.note')}
      </Typography.Paragraph>
      {error ? <Typography.Text type="danger">{error}</Typography.Text> : null}
      <div className="ag-console-output" role="log" aria-live="polite" onContextMenu={outputMenu}>
        {history.length === 0 ? (
          <Typography.Text type="secondary">{t('console.emptyOutput')}</Typography.Text>
        ) : (
          history.map((entry, index) => (
            <div key={`${entry.command}-${index}`} data-console-index={index} className="ag-console-entry">
              <div className="ag-console-command">
                <Tag color={entry.code === 0 ? 'green' : 'red'}>exit {entry.code}</Tag>
                <code>{entry.command}</code>
                {/* Duration is unit-formatted by Intl (lib/format), so it adds no copy and no
                    code-owned unit string; DESIGN.md 4.12.8 lists 耗时 as required per call. */}
                <span className="ag-console-duration">{formatDuration(entry.durationMs, i18n.language)}</span>
              </div>
              {entry.stdout ? <pre>{entry.stdout}</pre> : null}
              {entry.stderr ? <pre className="ag-console-stderr">{entry.stderr}</pre> : null}
            </div>
          ))
        )}
      </div>
    </Modal>
  );
}
