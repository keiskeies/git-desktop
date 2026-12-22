import { Fragment, useEffect, useMemo, useState } from 'react';
import { App as AntApp, Button, Checkbox, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import type {
  EolAssessmentDto,
  EolFlaggedDto,
  EolPolicyDto,
  EolUnreadableDto,
} from '../../api/types';
import { api, toApiError } from '../../api/commands';
import { useSettingsStore } from '../../store/settingsStore';
import { DialogBody, DialogError } from '../common/DialogForm';

export interface EolGuardDialogProps {
  open: boolean;
  repoId: string;
  /** The verdict the pre-flight produced for exactly these paths. */
  assessment: EolAssessmentDto;
  /**
   * The paths the commit would stage — the same array the caller was about to hand
   * `commit`. Passed through rather than derived from the assessment because
   * 「修复并提交」 re-reads the repository on the engine side and must be asked about
   * the whole scope, not about the rows that happened to be flagged.
   */
  paths: string[];
  /** Run the commit the user was already attempting, with the files untouched. */
  onCommitAsIs: () => void;
  /** Replay the commit after a successful fix, so the dialog cannot lose it. */
  onFixed: () => void;
  onClose: () => void;
}

/**
 * 「CRLF 警告」 (DESIGN.md 2.10.4 / 2.10.5).
 *
 * The dialog exists because the operation it interrupts is irreversible in a way the
 * user cannot see: `core.autocrlf` rewrites bytes on check-in, and a file whose
 * endings are *not* what the clean filter produces loses the difference permanently.
 * Everything on screen therefore serves one rule — say which files, in which
 * direction, and never imply a check ran when it did not.
 *
 * Consequences of that rule, which the shapes below all follow:
 *
 * * The three `EolAssessmentDto` states render as three different dialogs. A
 *   `unusable` repository rendered as an empty list would read as "checked, clean".
 * * Paths the engine could not answer for render as their own section, above the
 *   fold of the buttons, never as an absence of warnings.
 * * 「按原样提交」 is disabled rather than hidden when `core.safecrlf=true`, and the
 *   reason names the key: the user needs to know which setting to change, and a
 *   missing button teaches them nothing.
 * * 「不再提醒」 is an explicit checkbox rather than an automatic write, because
 *   2.10.5's 设置可关闭 is an escape hatch the user decides to take, not a side effect
 *   of clicking through a dialog.
 */
export function EolGuardDialog({
  open,
  repoId,
  assessment,
  paths,
  onCommitAsIs,
  onFixed,
  onClose,
}: EolGuardDialogProps) {
  const { t } = useTranslation();
  const { message } = AntApp.useApp();
  const [busy, setBusy] = useState(false);
  const [stopAsking, setStopAsking] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [failure, setFailure] = useState<{ text: string; detail: string | null } | null>(null);

  useEffect(() => {
    // The dialog is mounted with a fresh verdict each time it opens; carrying an
    // old refusal or an old checkbox across that boundary would let a decision made
    // for one commit apply to the next.
    setBusy(false);
    setStopAsking(false);
    setDetailsOpen(false);
    setFailure(null);
  }, [open, assessment]);

  const assessed = assessment.type === 'assessed' ? assessment : null;
  const unusable = assessment.type === 'unusable' ? assessment : null;
  const canCommitAsIs = assessment.type === 'suppressed' || (assessed?.blocksCommit ?? false) === false;

  const runFix = async () => {
    setBusy(true);
    setFailure(null);
    try {
      const result = await api.dispatch({ type: 'applyEolFix', repoId, paths });
      if (stopAsking && !(await persistGuardOff())) return;
      const parts = [t('commit.eolFixDone', { count: result.fixed.length })];
      if (result.skipped.length > 0) parts.push(t('commit.eolFixSkipped', { count: result.skipped.length }));
      if (result.skipped.length > 0) {
        // A skipped path is the engine's answer about a file it could not reach, and
        // the same row copy the dialog already uses explains it. Surfacing it here
        // rather than in the table is deliberate: the dialog closes on success, and a
        // file left unfixed must not be visible only in a table that is gone.
        const detail = result.skipped
          .map((row) => `${row.path}: ${t(reasonKey(row.reason))}`)
          .join(' ');
        message.warning(parts.join(' · ') + ' ' + detail);
      } else {
        message.success(parts.join(' · '));
      }
      onFixed();
    } catch (error) {
      const apiError = toApiError(error);
      setBusy(false);
      setFailure({
        text: t('commit.eolFixFailed') + ': ' + t(apiError.messageKey, { defaultValue: apiError.messageKey }),
        detail: apiError.context ?? null,
      });
    }
  };

  const runCommitAsIs = async () => {
    setBusy(true);
    setFailure(null);
    if (stopAsking && !(await persistGuardOff())) {
      // The commit itself was not attempted and nothing changed, so the dialog
      // returns to an interactive state instead of a dead end; the failure toast
      // already says what went wrong.
      setBusy(false);
      return;
    }
    onCommitAsIs();
  };

  /**
   * Applies 「不再提醒」 before the chosen action runs.
   *
   * Awaited, and a failure stops the action: a user who ticked the box and then got a
   * commit they did not expect a second time would have no way to learn that the
   * setting never landed. Writing the local document is also all this does — the
   * repository's own `core.safecrlf` is deliberately untouched, since that key is
   * shared with everyone who clones the repository (see `BehaviorSettings::crlf_guard`).
   */
  async function persistGuardOff(): Promise<boolean> {
    const previous = useSettingsStore.getState().settings.behavior.crlfGuard;
    useSettingsStore
      .getState()
      .patch((current) => ({ ...current, behavior: { ...current.behavior, crlfGuard: false } }));
    if (await useSettingsStore.getState().save()) {
      message.success(t('commit.eolGuardOffDone'));
      return true;
    }
    // Roll the in-memory document back to the value it held before the click, so the
    // settings page cannot show a switch the file disagrees with. `previous` is
    // captured above rather than re-read here: after the patch it is already `false`.
    useSettingsStore
      .getState()
      .patch((current) => ({ ...current, behavior: { ...current.behavior, crlfGuard: previous } }));
    message.error(t('commit.eolGuardOffFailed'));
    return false;
  }

  // Enter confirms the primary button (DESIGN.md 2.8), and the primary button is
  // whichever action does not surprise a reflexive press: 「按原样提交」 leaves the
  // files exactly as the user's editor wrote them, so while it is available it owns
  // Enter. Once `core.safecrlf` removes it, 「修复并提交」 is the only way forward and
  // takes the default.
  const primaryAction = canCommitAsIs ? runCommitAsIs : () => void runFix();
  const title = unusable ? t('commit.eolUnusableTitle') : t('commit.eolTitle');

  return (
    <Modal
      open={open}
      onCancel={busy ? undefined : onClose}
      footer={null}
      closable={!busy}
      width={680}
      className="ag-eol-dialog"
      title={title}
    >
      <DialogBody className="ag-eol-body" onSubmit={busy ? undefined : () => void primaryAction()}>
        {unusable ? <UnusableBlock key={unusable.key} raw={unusable.raw} settingKey={unusable.key} /> : null}

        {assessed ? (
          <>
            <p className="ag-dialog-text">
              {t('commit.eolIntro', { count: assessed.flagged.length })}
            </p>

            {assessed.flagged.length > 0 ? (
              <>
                <div className="ag-eol-table" role="table">
                  <div className="ag-eol-row is-head" role="row">
                    <span role="columnheader">{t('commit.eolColumnPath')}</span>
                    <span role="columnheader">{t('commit.eolColumnCurrent')}</span>
                    <span role="columnheader">{t('commit.eolColumnDirection')}</span>
                  </div>
                  {assessed.flagged.map((row) => (
                    <FlaggedRow key={row.path} row={row} />
                  ))}
                </div>
                <ConsequenceNotes rows={assessed.flagged} />
              </>
            ) : null}

            {assessed.unreadable.length > 0 ? (
              <UnreadableBlock rows={assessed.unreadable} />
            ) : null}

            {assessed.blocksCommit ? (
              <div className="ag-dialog-warning" role="note">
                {t('commit.eolBlocked')}
              </div>
            ) : null}

            <PolicyDetails policy={assessed.policy} open={detailsOpen} onToggle={() => setDetailsOpen((v) => !v)} />
          </>
        ) : null}

        <DialogError text={failure?.text ?? null} detail={failure?.detail ?? null} />

        <label className="ag-eol-stop" data-enter-skip="">
          <Checkbox checked={stopAsking} disabled={busy} onChange={(e) => setStopAsking(e.target.checked)} />
          <span className="ag-eol-stop-text">
            <span>{t('commit.eolGuardOff')}</span>
            <span className="ag-dialog-hint">{t('commit.eolGuardOffHint')}</span>
          </span>
        </label>

        <div className="ag-eol-footer">
          <Button onClick={onClose} disabled={busy}>
            {t('commit.cancel')}
          </Button>
          {/* Always rendered. In the `unusable` state it is the *only* action, which is
              the point: the guard could not read the repository's config, so it has no
              grounds to withhold a commit git itself may well accept. Hiding it would
              turn "I don't know" into "no" — a false refusal, and one the user cannot
              get around without leaving the app. 「修复并提交」 is absent there because
              it would need the same config to decide what to write, and would answer
              with the refusal this dialog is already describing. */}
          <Button
            type={unusable ? 'primary' : undefined}
            disabled={busy || !canCommitAsIs}
            title={canCommitAsIs ? undefined : t('commit.eolBlocked')}
            onClick={() => void runCommitAsIs()}
          >
            {t('eol.action.commit_as_is')}
          </Button>
          {unusable ? null : (
            <Button type="primary" loading={busy} onClick={() => void runFix()}>
              {t('eol.action.fix_and_commit')}
            </Button>
          )}
        </div>
      </DialogBody>
    </Modal>
  );
}

function FlaggedRow({ row }: { row: EolFlaggedDto }) {
  const { t } = useTranslation();
  return (
    <div className="ag-eol-row" role="row">
      <span className="ag-eol-path" role="cell" title={row.path}>
        {row.path}
      </span>
      <span className="ag-eol-profile" role="cell">
        {t(profileKey(row.profile))}
      </span>
      <span className={`ag-eol-direction is-${row.direction}`} role="cell">
        {t(directionKey(row.direction))}
      </span>
    </div>
  );
}

/**
 * The per-row spelling of the direction: `CRLF → LF`.
 *
 * The long form (`eol.warning.*`) is a full sentence, and a sentence repeated once per
 * row is unreadable at the ~200px a third grid column leaves after a path column that
 * must stay readable. It is also redundant: the direction follows from the resolved
 * policy, so a repository flags most of its files in the same direction and the table
 * would say the same thing N times. The sentence therefore moves below the table, once
 * per distinct direction ({@link ConsequenceNotes}), and the cell keeps only the byte
 * names. Both locales spell them identically because CRLF/LF are the names of byte
 * sequences — git's own messages leave them untranslated — but the string is still a
 * per-locale key so the arrow form remains one translatable decision.
 */
function directionKey(direction: EolFlaggedDto['direction']): string {
  return direction === 'crlf_to_lf' ? 'commit.eolFlipCrlfToLf' : 'commit.eolFlipLfToCrlf';
}

/**
 * What the rewrite costs, stated once per direction present in the table.
 *
 * Above the buttons rather than inside the table because it is the thing the two
 * buttons trade off: 「按原样提交」 accepts this consequence, 「修复并提交」 removes it.
 * Listing each direction at most once, in the order the engine declares them
 * (`EolDirection::CrlfToLf` then `LFToCrlf`), keeps the note's order independent of
 * which file happened to sort first in the working tree.
 */
function ConsequenceNotes({ rows }: { rows: EolFlaggedDto[] }) {
  const { t } = useTranslation();
  const present = useMemo(() => {
    const seen = new Set(rows.map((row) => row.direction));
    return DIRECTIONS.filter((direction) => seen.has(direction));
  }, [rows]);
  if (present.length === 0) return null;
  return (
    <ul className="ag-eol-notes">
      {present.map((direction) => (
        <li className={`ag-eol-note is-${direction}`} key={direction}>
          {t(direction === 'crlf_to_lf' ? 'eol.warning.crlf_to_lf' : 'eol.warning.lf_to_crlf')}
        </li>
      ))}
    </ul>
  );
}

/** Declaration order of `EolDirection`, so the notes never reorder with the file list. */
const DIRECTIONS: readonly EolFlaggedDto['direction'][] = ['crlf_to_lf', 'lf_to_crlf'];

/**
 * The `eol.profile.*` key for a file's current endings.
 *
 * A map rather than `t(\`eol.profile.${profile}\`)` for the same reason as
 * {@link reasonKey}: a template resolves at runtime but is invisible to `check-i18n`,
 * so a profile the engine adds later would fail silently at the user's eyes instead of
 * at the build.
 */
function profileKey(profile: EolFlaggedDto['profile']): string {
  switch (profile) {
    case 'empty':
      return 'eol.profile.empty';
    case 'crlf':
      return 'eol.profile.crlf';
    case 'lf':
      return 'eol.profile.lf';
    case 'mixed':
      return 'eol.profile.mixed';
    case 'lone_cr':
      return 'eol.profile.lone_cr';
  }
}

function UnreadableBlock({ rows }: { rows: EolUnreadableDto[] }) {
  const { t } = useTranslation();
  return (
    <div className="ag-eol-unreadable">
      <div className="ag-eol-note-head">{t('commit.eolUnreadable', { count: rows.length })}</div>
      {rows.map((row) => (
        <div className="ag-eol-note-row" key={row.path}>
          <span className="ag-eol-path" title={row.path}>
            {row.path}
          </span>
          <span className="ag-dialog-hint">{t(reasonKey(row.reason))}</span>
        </div>
      ))}
    </div>
  );
}

function UnusableBlock({ settingKey, raw }: { settingKey: string; raw: string }) {
  const { t } = useTranslation();
  return (
    <>
      <p className="ag-dialog-text">{t('eol.config_unusable')}</p>
      {/* Verbatim, in a selectable monospace line: the point is to let the user find
          this exact entry in their own config, so quoting it is the action. */}
      <div className="ag-eol-config">{t('commit.eolUnusableValue', { key: settingKey, raw })}</div>
    </>
  );
}

function PolicyDetails({
  policy,
  open,
  onToggle,
}: {
  policy: EolPolicyDto;
  open: boolean;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  const rows = useMemo(
    () => [
      { label: t('commit.eolPolicyAutocrlf'), value: t(policy.autoCrlfKey, { defaultValue: policy.autoCrlfKey }) },
      { label: t('commit.eolPolicyEol'), value: t(policy.coreEolKey, { defaultValue: policy.coreEolKey }) },
      { label: t('commit.eolPolicySafecrlf'), value: t(policy.safecrlfKey, { defaultValue: policy.safecrlfKey }) },
      { label: t('commit.eolPolicyPlatform'), value: t(policy.platformKey, { defaultValue: policy.platformKey }) },
    ],
    [policy, t],
  );
  return (
    <div className="ag-eol-policy">
      <button type="button" className="ag-eol-policy-toggle" onClick={onToggle} data-enter-skip="">
        {open ? t('commit.eolDetailsHide') : t('commit.eolDetailsShow')}
      </button>
      {open ? (
        <dl className="ag-eol-policy-list">
          {rows.map((row) => (
            // Direct children, not a wrapper div: the four pairs share one two-column
            // grid, so the value column lines up between rows.
            <Fragment key={row.label}>
              <dt>{row.label}</dt>
              <dd>{row.value}</dd>
            </Fragment>
          ))}
        </dl>
      ) : null}
    </div>
  );
}

/**
 * The `eol.unreadable.*` key behind a reason.
 *
 * Written as a map rather than a template over `reason` because the wire spelling and
 * the copy spelling are not identical — the DTO says `attributes_unknown`, the sentence
 * is about the file, not about the field name — and a `${row.reason}` interpolation
 * would look up a key that does not exist and silently render the raw code. Static
 * literals also let `check-i18n` see the keys; a template makes them invisible to it.
 */
function reasonKey(reason: EolUnreadableDto['reason']): string {
  switch (reason) {
    case 'attributes_unknown':
      return 'eol.unreadable.attributes';
    case 'missing':
      return 'eol.unreadable.missing';
    case 'too_large':
      return 'eol.unreadable.too_large';
    case 'io':
      return 'eol.unreadable.io';
  }
}

/**
 * Whether the pre-flight verdict is worth interrupting a commit for.
 *
 * Lives here rather than in the caller because it is the guard's contract, not the
 * commit panel's: DESIGN.md 2.10.4 triggers the dialog on 「即将提交 CRLF」, so the
 * trigger is a flagged file. The other two shapes decide differently —
 *
 * * `suppressed` never interrupts: the user asked not to be asked (2.10.5 设置可关闭),
 *   and the engine already skipped the content read, so there is nothing to show.
 * * `unusable` always interrupts even though nothing is flagged: the repository's
 *   config is unreadable, which means *every* commit's line-ending behaviour is
 *   unknown, and silence would be the guard claiming it checked.
 * * `assessed` with an empty list but non-empty `unreadable` does **not** interrupt.
 *   Those paths are files the guard could not look at — one over the size ceiling, one
 *   mid-write by another tool — which is a routine property of large working trees.
 *   Interrupting every commit in such a repository to say "we did not check that one"
 *   trains the user to click through the dialog, which costs more protection than it
 *   buys. When the dialog opens for a real flag, the same rows appear inside it as a
 *   note, so the omission is visible rather than hidden.
 */
export function shouldShowEolDialog(assessment: EolAssessmentDto): boolean {
  switch (assessment.type) {
    case 'suppressed':
      return false;
    case 'unusable':
      return true;
    case 'assessed':
      return assessment.flagged.length > 0;
  }
}
