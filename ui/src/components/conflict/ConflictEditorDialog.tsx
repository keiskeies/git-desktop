import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { App as AntApp, Button, Dropdown, Modal, Spin } from 'antd';
import type { MenuProps } from 'antd';
import {
  ArrowDownOutlined,
  ArrowUpOutlined,
  CheckOutlined,
  ColumnWidthOutlined,
  ThunderboltOutlined,
} from '@ant-design/icons';
import { useTranslation } from 'react-i18next';
import type {
  ConflictBlockDto,
  ConflictClassDto,
  ConflictContentDto,
  ConflictDetailDto,
  ConflictEditDto,
  ConflictEditOutcomeDto,
  ConflictResolutionDto,
  ConflictScopeDto,
  ConflictStyleDto,
} from '../../api/types';
import { api, isTauri } from '../../api/commands';
import {
  acceptSideGuidance,
  acceptSideVerb,
  conflictStateOfContent,
  runAcceptFileSideResolution,
  type ConflictFileSide,
} from '../../lib/conflictOps';
import { useAppStore } from '../../store/appStore';
import { useSettingsStore } from '../../store/settingsStore';
import { useExternalMerge } from '../../lib/externalRoles';
import { GIT_INPUT_READ_DEBOUNCE_MS } from '../../lib/debounce';
import { messageKeyOf, refreshRepoState } from '../../lib/repoOps';
import { DialogError } from '../common/DialogForm';
import { EmptyState, IconButton } from '../common/Ui';

export interface ConflictEditorDialogProps {
  open: boolean;
  path: string;
  onClose: () => void;
}

/**
 * A block this session already decided, captured from the block object the user
 * acted on (2.9.2 「已解决块折叠为绿色摘要行」).
 *
 * It is a record of an action the dialog itself took, not a re-reading of the
 * file: the engine drops a resolved block from its parse, so nothing downstream
 * can point at "block 3" any more. That is also why these rows are read-only —
 * un-deciding means restoring text, which is the file-level Revert's job (IDEA
 * offers 「Revert conflict resolution」 per file, not per hunk).
 */
interface ResolvedRow {
  ours: string;
  theirs: string;
}

/** What the engine currently says about the text it last read. */
interface ConflictRead {
  text: string;
  blocks: ConflictBlockDto[];
  open: number;
  /** `ConflictParseError` key when the markers cannot be read; null when they can. */
  damaged: string | null;
}

/** Projects a repaint payload onto the read shape. */
function readOf(outcome: ConflictEditOutcomeDto): ConflictRead {
  return {
    text: outcome.text,
    blocks: outcome.blocks,
    open: outcome.openCount,
    damaged: outcome.damaged ?? null,
  };
}

/**
 * Badge per engine class. The tooltip states the *proof* rather than a verdict:
 * shipping the classification is only useful if the user can see why a block is
 * safe to take in bulk and why another one is not.
 */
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

const SCOPE_KEYS: Record<ConflictScopeDto, string> = {
  both: 'conflict.applyAllScopeBoth',
  ours_only: 'conflict.applyAllScopeOurs',
  theirs_only: 'conflict.applyAllScopeTheirs',
};

/**
 * The one-click proposal's label (2.10.1 「简单冲突可一键」). `unresolved` is the
 * engine's *no decision* value, never a proposal, so it is excluded rather than
 * given a button that would silently do nothing.
 */
type ProposedResolution = Exclude<ConflictResolutionDto, 'unresolved'>;

const PROPOSAL_KEYS: Record<ProposedResolution, string> = {
  left: 'conflict.acceptLeft',
  right: 'conflict.acceptRight',
  both: 'conflict.acceptBoth',
};

/** Narrows the engine's proposal to the values that mean "take this content". */
function isProposal(value: ConflictResolutionDto): value is ProposedResolution {
  return value === 'left' || value === 'right' || value === 'both';
}

/** Batch scopes in menu order: widest trust first, then each side alone. */
const SCOPES: ConflictScopeDto[] = ['both', 'ours_only', 'theirs_only'];

/**
 * Character offset of the line that opens a block, for caret follow. Line
 * numbers come from the engine's read of this exact text, so a row can never
 * scroll the editor to another row's bytes.
 */
function lineStart(text: string, line: number): number {
  let offset = 0;
  for (let i = 0; i < line; i += 1) {
    const next = text.indexOf('\n', offset);
    if (next < 0) return text.length;
    offset = next + 1;
  }
  return offset;
}

/** First line of a side, for a one-line summary; empty side keeps its own copy. */
function sideSummary(side: string[], t: (key: string) => string): string {
  const first = side[0];
  if (first === undefined || first === '') return t('conflict.emptySide');
  return side.length > 1 ? `${first} …` : first;
}

/**
 * Three-way conflict editor (DESIGN.md 2.9.2/2.10.2/2.10.3, 5.4 合并工具三栏):
 * Ours / Base / Theirs read-only columns, an editable Result, per-block Accept
 * Left/Right, the engine-gated one-click fold, the scoped
 * 「Apply All Non-Conflicting Changes」 pass and a file-level Revert.
 *
 * The marker grammar and every judgement live in the Rust engine. This component
 * holds the text in the Result box plus the engine's answer about the last text
 * it read, and asks the engine to re-read after each structural change
 * (`editConflicts` / `autoApplyConflicts` are pure text-in/text-out). There is
 * deliberately no local parser and no resolution vector: a mirror of the
 * engine's renderer in this file had to agree with Rust by luck, and counting
 * "resolved" as "vector slots filled" misreported hand-edited text. Revert is
 * the text held before the machine pass, restored and re-read, so no second
 * model of "what the machine did" exists to drift.
 */
export function ConflictEditorDialog({ open, path, onClose }: ConflictEditorDialogProps) {
  const { t } = useTranslation();
  const { message, modal } = AntApp.useApp();
  const repoId = useAppStore((state) => state.activeRepoId);
  const openMergeTool = useExternalMerge();
  const autoApplyOnOpen = useSettingsStore((state) => state.settings.git.autoApplyNonConflicting);
  const copy = useCallback((key: string) => t(key, { defaultValue: key }), [t]);

  const [loading, setLoading] = useState(false);
  const [detail, setDetail] = useState<ConflictDetailDto | null>(null);
  const [content, setContent] = useState<ConflictContentDto | null>(null);
  const [read, setRead] = useState<ConflictRead | null>(null);
  const [result, setResult] = useState('');
  // Text from before the most recent machine pass, so Revert is a local restore.
  const [machineBefore, setMachineBefore] = useState<string | null>(null);
  const [resolvedRows, setResolvedRows] = useState<ResolvedRow[]>([]);
  // Text as loaded, the only honest "did the user change anything" baseline for
  // the discard prompt (a machine pass also changes it, and that too is unsaved).
  const [pristine, setPristine] = useState('');
  const [notice, setNotice] = useState<string | null>(null);
  const [baseOpen, setBaseOpen] = useState(true);
  const [active, setActive] = useState(0);
  const [busy, setBusy] = useState(false);
  // Rendered text, not a key: the notes below interpolate the engine's counts,
  // and a key kept in state would reach the DOM with a literal `{{count}}`.
  const [error, setError] = useState<string | null>(null);
  const resultRef = useRef<HTMLTextAreaElement | null>(null);
  const seqRef = useRef(0);
  const readTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const resultValueRef = useRef('');

  resultValueRef.current = result;

  // The dialog is a document session: every derived field is reset before the
  // load so a previous file's text, summary rows or revert anchor cannot bleed
  // into this one.
  useEffect(() => {
    if (!open || !repoId || !path) return;
    if (!isTauri()) {
      setError(t('diff.notTauri'));
      return;
    }
    const seq = ++seqRef.current;
    const mine = () => seqRef.current === seq;
    setLoading(true);
    setError(null);
    setDetail(null);
    setContent(null);
    setRead(null);
    setResult('');
    setPristine('');
    setMachineBefore(null);
    setResolvedRows([]);
    setNotice(null);
    setActive(0);
    void (async () => {
      try {
        const [nextDetail, nextContent] = await Promise.all([
          api.dispatch({ type: 'conflictDetail', repoId, path }),
          api.dispatch({ type: 'conflictContent', repoId, path }).catch(() => null),
        ]);
        if (!mine()) return;
        const initial: ConflictRead = {
          // The worktree text is the only text the user edits. It is absent only
          // when there is nothing to edit at all: no worktree file (a
          // modify/delete conflict, handled outside the editor) or an empty file.
          text: nextDetail.merged ?? '',
          blocks: nextDetail.blocks,
          open: nextDetail.conflictCount,
          damaged: nextDetail.parseError ?? null,
        };
        setDetail(nextDetail);
        setContent(nextContent);
        setRead(initial);
        setResult(initial.text);
        setPristine(initial.text);
        setLoading(false);
        // 2.10.3 「自动应用非冲突更改」 (Settings ▸ Git switch, live): a
        // Both-scoped pass on the text as loaded, so there is nothing human to
        // overwrite. A zero-decision pass is explained, never silent — the
        // returned style says whether the engine refused to guess (plain merge
        // style carries no ancestor) or the blocks simply need a person.
        if (!autoApplyOnOpen || nextDetail.binary || nextDetail.parseError) return;
        if (nextDetail.blocks.length === 0) return;
        const plan = await api.dispatch({
          type: 'autoApplyConflicts',
          repoId,
          path,
          text: initial.text,
          scope: 'both',
        });
        if (!mine()) return;
        commitPass(
          initial.text,
          plan.outcome,
          plan.decisions.map((decision) => decision.block),
          nextDetail.style,
          initial.blocks,
        );
      } catch (failure) {
        if (!mine()) return;
        setError(copy(messageKeyOf(failure)));
        setLoading(false);
      }
    })();
    // autoApplyOnOpen is deliberately read once per open: toggling the setting
    // while a conflict is open must not retroactively fire a pass into it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, repoId, path]);

  /**
   * Paints one machine pass. `before` is the text the pass was asked about (the
   * Revert anchor) and `passedBlocks` the blocks it chose between, so a summary
   * row can name the content that was taken without re-reading the file.
   */
  const commitPass = useCallback(
    (
      before: string,
      outcome: ConflictEditOutcomeDto,
      decisionBlocks: number[],
      style: ConflictStyleDto | undefined,
      passedBlocks: ConflictBlockDto[],
    ) => {
      const next = readOf(outcome);
      setRead(next);
      setResult(next.text);
      setLoading(false);
      const summaries = decisionBlocks
        .map((index) => passedBlocks.find((block) => block.region.block === index))
        .filter((block): block is ConflictBlockDto => block !== undefined)
        .map((block) => ({
          ours: sideSummary(block.ours, t),
          theirs: sideSummary(block.theirs, t),
        }));
      if (summaries.length > 0) {
        // Keep the oldest anchor: reverting after a second pass must undo every
        // machine decision, never strand the first pass.
        setMachineBefore((current) => current ?? before);
        setResolvedRows((current) => [...current, ...summaries]);
        setNotice(`${t('conflict.appliedCount', { count: summaries.length })} ${t('conflict.autoAppliedBanner')}`);
      } else if (decisionBlocks.length > 0) {
        // The engine reported decisions for blocks this list did not show — it
        // knows the text, this list does not, so the count is what is stated.
        setMachineBefore((current) => current ?? before);
        setNotice(`${t('conflict.appliedCount', { count: decisionBlocks.length })} ${t('conflict.autoAppliedBanner')}`);
      } else {
        setNotice(style === 'merge' ? t('conflict.noneToApplyMerge') : t('conflict.noneToApplyWithBase'));
      }
    },
    [t],
  );

  const blocks = useMemo<ConflictBlockDto[]>(() => read?.blocks ?? [], [read]);
  const binary = detail?.binary ?? false;
  // The engine fills a side of `conflict_content` exactly when that index stage
  // exists (session.rs `conflict_content` reads the three stages), so the three
  // presences here are `from_stages`' three bits — this is how the editor learns
  // the state the row's `ChangeDto.conflict` already carries. Absent content
  // read (the load `.catch`es to null) or the all-absent shape stays
  // unverified, which keeps the pre-gate flow with the runner's `sideMissing`
  // guard rather than guessing a state from missing data.
  const conflictState = useMemo(() => (content ? conflictStateOfContent(content) : undefined), [content]);
  // 2.9.2 「2/5 conflicts resolved」: the denominator is fixed by the load that
  // opened the file and the numerator is read off the current text by the engine.
  const total = detail?.conflictCount ?? 0;
  const openCount = read?.open ?? 0;
  const resolvedCount = Math.max(0, total - openCount);
  const damaged = read?.damaged ?? null;
  const canEdit = Boolean(read) && !binary && !busy;
  // The summary rows describe decisions this session made. They are only shown
  // while the engine's count agrees with them: after a hand edit that re-adds or
  // removes markers, the rows would be a history lesson presented as a status,
  // so they step aside for the counter, which is never wrong.
  const summariesVisible = !damaged && resolvedRows.length > 0 && resolvedRows.length === resolvedCount;
  // A file the engine has no blocks for and no text of (modify/delete and the
  // other stage-shape conflicts) has nothing to splice; say so instead of
  // offering an empty editor (2.9.2 边界 「重命名冲突提示手动处理」).
  const needsManual = !binary && read !== null && read.text === '' && blocks.length === 0 && !damaged;
  const damagedText = damaged ? t(damaged, { defaultValue: damaged }) : null;

  // Caret follow: jump to the line the engine says opens the active block.
  useEffect(() => {
    const node = resultRef.current;
    const region = blocks[active]?.region;
    if (!node || !region) return;
    const from = lineStart(node.value, region.start);
    const eol = node.value.indexOf('\n', from);
    node.focus();
    node.setSelectionRange(from, eol < 0 ? node.value.length : eol);
  }, [active, blocks]);

  /**
   * Runs one engine pass over the text currently in the Result box.
   *
   * The textarea, not the last read, is the source text: a click can arrive
   * while the re-read after typing is still debounced, and the bytes on screen
   * are what the user is deciding about. If typing happened between sending and
   * answering, the pass is replayed against the newest text rather than writing
   * an answer about a stale buffer over the user's keys.
   */
  const runPass = useCallback(
    async <R,>(
      run: (text: string) => Promise<R>,
      outcomeOf: (response: R) => ConflictEditOutcomeDto,
      onPass: (outcome: ConflictEditOutcomeDto, response: R, sent: string) => void,
    ) => {
      if (!repoId || !path || busy) return;
      const first = resultValueRef.current;
      setBusy(true);
      setError(null);
      try {
        let response = await run(first);
        let sent = first;
        const latest = resultValueRef.current;
        if (latest !== first) {
          // Typing raced the pass; the answer above describes bytes that are no
          // longer in the box, so ask again about the newest ones.
          response = await run(latest);
          sent = latest;
        }
        const outcome = outcomeOf(response);
        onPass(outcome, response, sent);
        if (outcome.unknownBlocks.length > 0) {
          // Appended rather than replacing: the pass result above is still true
          // about the text that was answered, this only adds that the answer was
          // not about every block the user asked about.
          setNotice((current) => {
            const stale = t('conflict.stalePass', { count: outcome.unknownBlocks.length });
            return current ? `${current} ${stale}` : stale;
          });
        }
      } catch (failure) {
        setError(copy(messageKeyOf(failure)));
      } finally {
        setBusy(false);
      }
    },
    [repoId, path, busy, t, copy],
  );

  /** One block decided by a button (2.9.2 per-block Accept). */
  const decide = (block: ConflictBlockDto, resolution: ConflictResolutionDto) => {
    if (!canEdit) return;
    const passed = read?.blocks ?? [];
    const position = passed.findIndex((candidate) => candidate.region.block === block.region.block);
    if (position >= 0) {
      // The decided row disappears and the ones after it shift up, so the
      // selection follows the content the user was looking at instead of the
      // file end. `Math.max` guards the last row.
      setActive(Math.min(position, Math.max(0, passed.length - 2)));
    }
    const decided = block;
    void runPass(
      (text) =>
        api.dispatch({
          type: 'editConflicts',
          repoId: repoId ?? '',
          path,
          text,
          edits: [{ block: decided.region.block, resolution } satisfies ConflictEditDto],
        }),
      (response) => response,
      (outcome) => {
        setRead(readOf(outcome));
        setResult(outcome.text);
        // A hand-picked decision is not a machine decision: it stays if the next
        // batch pass is reverted, and it is what the user just asked for.
        setMachineBefore(null);
        setResolvedRows((current) => [
          ...current,
          { ours: sideSummary(decided.ours, t), theirs: sideSummary(decided.theirs, t) },
        ]);
        setNotice(null);
      },
    );
  };

  /** 2.10.3 「Apply All Non-Conflicting Changes」, 「可仅左/右」. */
  const applyAll = (scope: ConflictScopeDto) => {
    if (!canEdit || damaged) return;
    const passed = read?.blocks ?? [];
    void runPass(
      (text) =>
        api.dispatch({ type: 'autoApplyConflicts', repoId: repoId ?? '', path, text, scope }),
      (response) => response.outcome,
      (outcome, response, sent) => {
        // Each decision's `block` indexes the text the pass was asked about,
        // which `passed` describes as far as it still can: an index this list no
        // longer has is skipped by `commitPass`, and the engine's own count is
        // what the notice states. `runPass` adds the stale explanation on top.
        commitPass(sent, outcome, response.decisions.map((decision) => decision.block), detail?.style, passed);
      },
    );
  };

  /** Pure UI-side revert: put the pre-pass text back and let the engine re-read it. */
  const revertApplied = () => {
    if (!repoId || !path || !machineBefore || busy) return;
    const anchor = machineBefore;
    setBusy(true);
    setError(null);
    void (async () => {
      try {
        const outcome = await api.dispatch({
          type: 'editConflicts',
          repoId,
          path,
          text: anchor,
          edits: [],
        });
        setRead(readOf(outcome));
        setResult(outcome.text);
        setMachineBefore(null);
        setResolvedRows([]);
        setNotice(t('conflict.revertDone'));
      } catch (failure) {
        setError(copy(messageKeyOf(failure)));
      } finally {
        setBusy(false);
      }
    })();
  };

  const scopeMenu: MenuProps = {
    items: SCOPES.map((scope) => ({ key: scope, label: t(SCOPE_KEYS[scope]) })),
    onClick: ({ key }) => applyAll(key as ConflictScopeDto),
  };

  /**
   * 2.9.2 「全部解决后启用 Save & Mark Resolved」.
   *
   * The gate is re-checked against the exact bytes about to be written rather
   * than trusting the debounced read: `saveResolution` also runs `git add`, and
   * staging a file that still carries `<<<<<<<` would tell git a conflict is
   * settled while the file says otherwise. Same refusal while the markers cannot
   * be read, because "unreadable" is not "resolved".
   */
  const save = useCallback(async () => {
    if (!repoId || !path || busy) return;
    const text = resultValueRef.current;
    setBusy(true);
    setError(null);
    try {
      const check = await api.dispatch({ type: 'editConflicts', repoId, path, text, edits: [] });
      if (check.damaged) {
        setRead(readOf(check));
        setBusy(false);
        setError(copy(check.damaged));
        return;
      }
      if (check.openCount > 0) {
        setRead(readOf(check));
        setBusy(false);
        setError(t('conflict.saveBlocked', { count: check.openCount }));
        return;
      }
      const snapshot = await api.dispatch({ type: 'saveResolution', repoId, path, content: text });
      useAppStore.getState().applySnapshot(snapshot);
      setBusy(false);
      message.success(t('conflict.saved'));
      await refreshRepoState(repoId);
      onClose();
    } catch (failure) {
      setBusy(false);
      setError(copy(messageKeyOf(failure)));
    }
  }, [repoId, path, busy, message, t, copy, onClose]);

  /** 2.9.2 边界 「二进制冲突只提供选择某一侧」: no text to splice, so the side
   *  is written and resolved in one step. 2.10.5 「文件级按钮需确认」 applies:
   *  this is a file-level Accept, so the runner in lib/conflictOps.ts asks
   *  first (binary has no block count to name, hence its count-free copy) and
   *  owns the write lane; the dialog closes only when the write happened.
   *  The content read already loaded names the state, so the runner gates the
   *  verb class: a deletion side gets the removal confirmation here, and a
   *  side the index does not have is refused by the runner's guidance toast
   *  with the buttons below disabled from even asking. */
  const acceptBinary = async (side: ConflictFileSide) => {
    if (!repoId || !path || busy) return;
    const outcome = await runAcceptFileSideResolution(
      { t, message, setBusy },
      { repoId, path, side, state: conflictState },
      // Bound through an arrow: AntD's instance methods may close over the
      // modal context, so the runner must receive a plain function.
      (options) => modal.confirm(options),
    );
    if (outcome === 'saved' || outcome === 'removed') onClose();
  };

  /** Closing throws away an unsaved Result, so it is confirmed (2.9.7 安全撤销
   *  spirit: nothing is lost without a word). */
  const requestClose = () => {
    if (result === pristine || binary) {
      onClose();
      return;
    }
    modal.confirm({
      title: t('conflict.discardTitle'),
      content: t('conflict.discardBody'),
      okText: t('conflict.discardOk'),
      cancelText: t('context.cancel'),
      okButtonProps: { danger: true },
      onOk: onClose,
    });
  };

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
        event.preventDefault();
        void save();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, save]);

  /**
   * Typing is re-read by the engine, debounced, so the rows, the counter and the
   * save gate keep describing what is on screen without this file knowing what a
   * conflict marker looks like. `edits: []` is the identity pass: it answers with
   * the same text, so the buffer is never rewritten under the caret.
   */
  const onResultChange = (value: string) => {
    setResult(value);
    if (readTimerRef.current) clearTimeout(readTimerRef.current);
    readTimerRef.current = setTimeout(() => {
      readTimerRef.current = null;
      if (!repoId || !path) return;
      void (async () => {
        try {
          const outcome = await api.dispatch({
            type: 'editConflicts',
            repoId,
            path,
            text: resultValueRef.current,
            edits: [],
          });
          // Only the structure is replaced. If the user typed while this was in
          // flight the answer is about older bytes, so the next debounce answers
          // about the newest ones; the buffer itself is left alone.
          if (outcome.text === resultValueRef.current || outcome.text === value) {
            setRead(readOf(outcome));
          }
        } catch (failure) {
          setError(copy(messageKeyOf(failure)));
        }
      })();
    }, GIT_INPUT_READ_DEBOUNCE_MS);
  };

  useEffect(
    () => () => {
      if (readTimerRef.current) clearTimeout(readTimerRef.current);
    },
    [],
  );

  const goTo = (delta: 1 | -1) => {
    if (blocks.length === 0) return;
    setActive((current) => (current + delta + blocks.length) % blocks.length);
  };

  const renderPane = (title: string, text: string | undefined, className: string) => (
    <div className={`ag-conflict-pane ${className}`}>
      <div className="ag-conflict-pane-title">{title}</div>
      <pre className="ag-conflict-pre" tabIndex={0}>
        {text && text.length > 0 ? text : <span className="ag-conflict-empty">{t('conflict.noBlockSide')}</span>}
      </pre>
    </div>
  );

  return (
    <Modal
      open={open}
      onCancel={requestClose}
      width="100%"
      style={{ maxWidth: 'var(--ag-threepane-modal-max)' }}
      title={
        <div className="ag-conflict-title">
          <span className="ag-conflict-path" title={path}>
            {t('conflict.editorTitle', { path })}
          </span>
          {/* Hidden rather than zeroed while the markers are unreadable: a count
              the engine cannot support reads as an answer, not as "no idea". */}
          {!damaged ? (
            <span className="ag-conflict-counter">
              {t('conflict.counter', { resolved: resolvedCount, total })}
            </span>
          ) : null}
        </div>
      }
      className="ag-conflict-modal"
      destroyOnHidden
      footer={
        <div className="ag-conflict-footer">
          {/* 2.10.2/2.14.4: the external merge tool edits its own copy; marking
              resolved stays on this dialog's save path, so launching it never
              commits anything. A binary conflict has no text to merge — the
              binary lane's ours/theirs buttons are the answer. */}
          <IconButton
            title={t('conflict.externalMergeTool')}
            icon={<ColumnWidthOutlined />}
            disabled={binary || !repoId}
            hint={binary ? t('conflict.mergeToolBinaryDisabled') : undefined}
            onClick={() => repoId && openMergeTool(repoId, path)}
          />
          <span className="ag-toolbar-spacer" />
          <Button onClick={requestClose}>{t('context.cancel')}</Button>
          <Button
            type="primary"
            disabled={binary || busy || !read || needsManual || Boolean(damaged) || openCount > 0}
            loading={busy}
            onClick={() => void save()}
            title={damaged ? t('conflict.damagedSaveBlocked') : openCount > 0 ? t('conflict.saveBlocked', { count: openCount }) : undefined}
          >
            {t('conflict.save')}
          </Button>
        </div>
      }
    >
      {loading ? (
        <div className="ag-conflict-loading">
          <Spin size="small" /> <span>{t('diff.loading')}</span>
        </div>
      ) : error && !read ? (
        <EmptyState title={t('conflict.loadFailed')} hint={error} />
      ) : read ? (
        <div className="ag-conflict-body">
          {binary ? (
            <div className="ag-conflict-binary">
              <div className="ag-conflict-binary-title">{t('conflict.binaryTitle')}</div>
              <div className="ag-conflict-binary-hint">{t('conflict.binaryHint')}</div>
              <div className="ag-conflict-binary-actions">
                {/* A side the index does not hold cannot be "chosen": the
                    button that only ever ends in a refusal is disabled and
                    says why (2.9.3 置灰并显示原因), from the same guidance the
                    runner's own last-resort toast prints. */}
                <Button
                  size="small"
                  loading={busy}
                  disabled={conflictState !== undefined && acceptSideVerb(conflictState, 'ours') === 'none'}
                  title={conflictState !== undefined && acceptSideVerb(conflictState, 'ours') === 'none' ? acceptSideGuidance(t, conflictState) : undefined}
                  onClick={() => void acceptBinary('ours')}
                >
                  {t('conflict.chooseOurs')}
                </Button>
                <Button
                  size="small"
                  loading={busy}
                  disabled={conflictState !== undefined && acceptSideVerb(conflictState, 'theirs') === 'none'}
                  title={conflictState !== undefined && acceptSideVerb(conflictState, 'theirs') === 'none' ? acceptSideGuidance(t, conflictState) : undefined}
                  onClick={() => void acceptBinary('theirs')}
                >
                  {t('conflict.chooseTheirs')}
                </Button>
              </div>
              <div className="ag-conflict-binary-hint">{t('conflict.manualDisabled')}</div>
            </div>
          ) : (
            <>
              <div className="ag-conflict-toolbar">
                <IconButton
                  title={t('conflict.prevConflict')}
                  icon={<ArrowUpOutlined />}
                  disabled={blocks.length === 0}
                  onClick={() => goTo(-1)}
                />
                <IconButton
                  title={t('conflict.nextConflict')}
                  icon={<ArrowDownOutlined />}
                  disabled={blocks.length === 0}
                  onClick={() => goTo(1)}
                />
                <span className="ag-toolbar-divider" />
                <span className="ag-conflict-counter">
                  {t('conflict.unresolved', { count: openCount })}
                </span>
                <span className="ag-toolbar-spacer" />
                {/* The scope is the user's trust statement for this pass; the
                    engine still refuses anything its ancestor evidence cannot
                    prove either way, and says so in the notice line. */}
                <Dropdown menu={scopeMenu} disabled={!canEdit || damaged !== null} trigger={['click']}>
                  <Button
                    size="small"
                    icon={<ThunderboltOutlined />}
                    loading={busy}
                    title={damaged ? t('conflict.damagedHint') : undefined}
                  >
                    {t('conflict.applyAll')}
                  </Button>
                </Dropdown>
                {machineBefore !== null ? (
                  <Button size="small" disabled={busy} onClick={revertApplied}>
                    {t('conflict.revertAll')}
                  </Button>
                ) : null}
                <button
                  type="button"
                  className={`ag-toggle-btn ${baseOpen ? 'is-active' : ''}`}
                  aria-pressed={baseOpen}
                  onClick={() => setBaseOpen((value) => !value)}
                  title={t('conflict.baseToggle')}
                >
                  {t('conflict.base')}
                </button>
              </div>

              {damagedText ? <div className="ag-conflict-notice is-damaged">{damagedText}</div> : null}
              {needsManual ? <div className="ag-conflict-notice">{t('conflict.manualNeeded')}</div> : null}

              <div className={`ag-conflict-columns ${baseOpen ? '' : 'is-two'}`}>
                {renderPane(t('conflict.ours'), content?.ours, 'is-ours')}
                {baseOpen ? renderPane(t('conflict.base'), content?.base, 'is-base') : null}
                {renderPane(t('conflict.theirs'), content?.theirs, 'is-theirs')}
              </div>

              <div className="ag-conflict-blocks" role="list" aria-label={t('conflict.blocks')}>
                {summariesVisible
                  ? resolvedRows.map((row, index) => (
                      <div
                        key={`resolved-${index}-${row.ours}`}
                        className="ag-conflict-block is-resolved"
                        role="listitem"
                        title={`${row.ours} / ${row.theirs}`}
                      >
                        {/* Same five grid tracks as a live row (5.4 grid in
                            app.css), so a folded row sits in the same columns as
                            the rows below it instead of floating in its own
                            layout. The state cell keeps the green of
                            `.ag-conflict-block-state` (5.9 conflict green is
                            amber, so green here means "this one is settled"). */}
                        <span className="ag-conflict-block-index">{index + 1}</span>
                        <span className="ag-conflict-block-preview is-ours">{row.ours}</span>
                        <span className="ag-conflict-block-preview is-theirs">{row.theirs}</span>
                        <span className="ag-conflict-block-state">
                          <CheckOutlined /> {t('conflict.blockResolved')}
                        </span>
                        <span className="ag-conflict-block-actions" />
                      </div>
                    ))
                  : null}
                {blocks.length === 0 && !summariesVisible ? (
                  <div className="ag-conflict-blocks-empty">
                    {damaged ? t('conflict.damagedBlocks') : t('conflict.noMarkers')}
                  </div>
                ) : null}
                {blocks.map((block, index) => {
                  const classKey = CLASS_KEYS[block.class.type];
                  // The "only theirs changed" badge reads per side: the engine's
                  // `take` names the side the evidence points at, so the badge
                  // names the *other* one as the untouched one.
                  const badge =
                    block.class.type === 'non_conflicting' && block.class.take === 'ours'
                      ? {
                          label: 'conflict.classNonConflictingTheirs',
                          hint: 'conflict.classHintNonConflictingTheirs',
                        }
                      : classKey;
                  const proposal = block.simple && isProposal(block.simple) ? block.simple : null;
                  const disabledReason = damaged ? t('conflict.damagedHint') : undefined;
                  // Every row here is open by construction: a resolved block has
                  // no markers left, so the engine's read of the text no longer
                  // contains it. That is why there is no per-row resolved state.
                  return (
                    <div
                      key={`${index}-${block.region.start}-${block.ours[0] ?? ''}-${block.theirs[0] ?? ''}`}
                      role="listitem"
                      className={`ag-conflict-block ${index === active ? 'is-active' : ''}`}
                      onClick={() => setActive(index)}
                    >
                      <span className="ag-conflict-block-index">{resolvedCount + index + 1}</span>
                      <span className="ag-conflict-block-preview is-ours" title={block.ours.join('\n')}>
                        {sideSummary(block.ours, t)}
                      </span>
                      <span className="ag-conflict-block-preview is-theirs" title={block.theirs.join('\n')}>
                        {sideSummary(block.theirs, t)}
                      </span>
                      <span className="ag-conflict-block-state" title={t(badge.hint)}>
                        {t(badge.label)}
                      </span>
                      <span className="ag-conflict-block-actions">
                        {/* 2.10.1 one-click: rendered only where the engine's
                            gate filled in an action, so a Conflicting or
                            base-less block can never be folded wholesale. The
                            value is sent back verbatim — widening the gate later
                            needs no change here. */}
                        {proposal ? (
                          <Button
                            size="small"
                            type="primary"
                            disabled={!canEdit}
                            title={disabledReason ?? t('conflict.oneClickHint')}
                            onClick={(event) => {
                              event.stopPropagation();
                              setActive(index);
                              decide(block, proposal);
                            }}
                          >
                            {t(PROPOSAL_KEYS[proposal])}
                          </Button>
                        ) : null}
                        <Button
                          size="small"
                          disabled={!canEdit}
                          title={disabledReason}
                          onClick={(event) => {
                            event.stopPropagation();
                            setActive(index);
                            decide(block, 'left');
                          }}
                        >
                          {t('conflict.acceptLeft')}
                        </Button>
                        <Button
                          size="small"
                          disabled={!canEdit}
                          title={disabledReason}
                          onClick={(event) => {
                            event.stopPropagation();
                            setActive(index);
                            decide(block, 'right');
                          }}
                        >
                          {t('conflict.acceptRight')}
                        </Button>
                      </span>
                    </div>
                  );
                })}
              </div>

              <div className="ag-conflict-result">
                <div className="ag-conflict-result-title">{t('conflict.result')}</div>
                <textarea
                  ref={resultRef}
                  className="ag-conflict-textarea"
                  value={result}
                  spellCheck={false}
                  disabled={binary || busy}
                  onChange={(event) => onResultChange(event.target.value)}
                />
              </div>
              {notice ? <div className="ag-conflict-notice">{notice}</div> : null}
              <DialogError text={error} />
              {!binary && !damaged && !needsManual ? (
                <div className="ag-dialog-hint">{t('conflict.saveHint')}</div>
              ) : null}
            </>
          )}
        </div>
      ) : null}
    </Modal>
  );
}
