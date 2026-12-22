import { Button, Modal } from 'antd';
import { useTranslation } from 'react-i18next';
import type { SpaceAdviceDto, SpaceVolumeDto } from '../../api/types';
import { formatSize } from '../../lib/diffLayout';
import { DialogBody } from '../common/DialogForm';

export interface SpaceGuardDialogProps {
  open: boolean;
  /** The advisory the pre-flight produced for exactly the paths being committed. */
  advice: SpaceAdviceDto;
  /** Run the commit the user was already attempting — the advisory never refuses it. */
  onCommitAnyway: () => void;
  /** Back to the commit panel with nothing changed. */
  onClose: () => void;
}

/**
 * 「磁盘空间预检」 (DESIGN.md 2.10.3 「磁盘空间 / 权限不足 | 写操作 | 预检提示，避免半途失败」, D119).
 *
 * An interrupting dialog rather than a toast on purpose: a notice that appears while
 * the commit is already launching prevents nothing, and the point of 2.7's 预检 is to
 * stop the half-finished failure. What the dialog must not do is overclaim: every
 * number on screen comes from `formatSize` applied to the engine's raw byte counts
 * (`space.rs`'s `Advice::Tight` doc fixes that division of labour — a second formatter
 * would round independently of the disk tool the reader cross-checks against), and the
 * estimate is a deliberate overestimate for many-small-file and compressible-content
 * commits, which is stated out loud rather than hidden, because a warning the user
 * cannot interpret reads as a bug.
 *
 * The volume is named by the role the engine chose, never re-derived here: the DTO's
 * `volume` field says which disk `freeBytes` was read from, and `space.rs`'s
 * `VolumeRole` doc is explicit that a second place deciding "store or worktree" is a
 * second place that can disagree — invisibly pricing one drive and blaming another.
 * For a commit the answer is always the store (`volume_for`'s `ObjectWrite` arm, which
 * follows `GIT_DIR`, linked worktrees and submodules to the common directory), but the
 * sentence renders whatever role arrives rather than assuming it.
 *
 * There is no 「不再提醒」 checkbox here even though the EOL guard has one: this switch
 * is a plain app-level setting (no repository-side git key exists for free space), so
 * it is turned off on the settings page only — one way to persist a setting, not two.
 */
export function SpaceGuardDialog({ open, advice, onCommitAnyway, onClose }: SpaceGuardDialogProps) {
  const { t } = useTranslation();
  const figures = spaceFigures(advice);
  // Read off `advice` rather than `figures`: a refused figure must not also lose the
  // disk name — the blind sentence is still an instruction about a specific drive.
  const volumeName = advice.type === 'tight' ? t(VOLUME_KEYS[advice.volume]) : '';
  return (
    <Modal
      open={open}
      onCancel={onClose}
      footer={null}
      closable
      // One paragraph, one explanation, two buttons: the width of the app's other
      // single-paragraph confirmations (e.g. the conflict-continue modal).
      width={460}
      className="ag-space-dialog"
      title={t('commit.spaceTitle')}
    >
      {/* Enter belongs to 「仍然提交」 (DESIGN.md 2.8 "Enter confirms the primary
          button"): the user already asked to commit and this dialog only interrupted,
          the engine never refuses anything, so the reflexive Enter runs the action
          they requested at the cost of one warning, not the one that silently drops
          it. Cancel carries `data-enter-skip` for the same reason in reverse — a
          stray Enter must never read as "do nothing". */}
      <DialogBody className="ag-space-body" onSubmit={onCommitAnyway}>
        {/* `spaceShortBlind` renders only if `formatSize` refuses a number the engine
            sent (undefined on a tight arm — a wire shape that should not exist). It
            states the same verdict without figures rather than stating nothing. */}
        <p className="ag-dialog-text">
          {figures
            ? t('commit.spaceShort', { needed: figures.needed, free: figures.free, volume: volumeName })
            : t('commit.spaceShortBlind', { volume: volumeName })}
        </p>
        <p className="ag-dialog-hint">{t('commit.spaceOverestimate')}</p>
        <p className="ag-dialog-hint">{t('commit.spaceOffHint')}</p>
        {/* No DialogError row: this dialog dispatches nothing, so there is no failure
            it could own. The commit runs after the dialog closes and reports through
            the panel's existing outcome lanes. */}
        <div className="ag-space-footer">
          <Button onClick={onClose} data-enter-skip="">
            {t('commit.cancel')}
          </Button>
          <Button type="primary" onClick={onCommitAnyway}>
            {t('commit.spaceCommitAnyway')}
          </Button>
        </div>
      </DialogBody>
    </Modal>
  );
}

/**
 * The two figures plus the priced volume's role, rendered through the app's single
 * byte formatter.
 *
 * Returns `null` when either count cannot be formatted (the DTO's fields are `number`
 * but arrive over the wire, and `formatSize` answers `null` for absent input) — the
 * dialog then says the verdict without numbers rather than showing 「undefined」. Kept
 * separate from the component so the formatting decision is unit-testable against
 * `formatSize` itself, not against a copy of its output. The volume role passes
 * through untranslated — the *naming* is copy (`VOLUME_KEYS`), this decides nothing
 * about which disk was measured.
 */
export function spaceFigures(advice: SpaceAdviceDto): { needed: string; free: string; volumeKey: SpaceVolumeDto } | null {
  if (advice.type !== 'tight') return null;
  const needed = formatSize(advice.neededBytes);
  const free = formatSize(advice.freeBytes);
  if (needed === null || free === null) return null;
  return { needed, free, volumeKey: advice.volume };
}

/**
 * Which noun names the priced disk. A `Record` over the union is the one shape the
 * compiler checks in both directions: a third `SpaceVolumeDto` arm in `api/types.ts`
 * fails here until copy exists for it, instead of rendering a raw `git_status`-style
 * wire token on screen. Written as literal `commit.*` keys (not computed strings)
 * because check-i18n.mjs resolves literal `t('…')` arguments only — a key built at
 * runtime is invisible to that gate, so the map keeps the literals and the component
 * passes the lookup result through `t`.
 */
const VOLUME_KEYS: Record<SpaceVolumeDto, 'commit.spaceVolumeStore' | 'commit.spaceVolumeWorktree'> = {
  store: 'commit.spaceVolumeStore',
  worktree: 'commit.spaceVolumeWorktree',
};

/**
 * Whether the advisory is worth interrupting a commit for.
 *
 * `tight` is the only arm, and the rule is simply "it fires when the engine says so":
 * the engine folds guard-off, empty selection, an unreadable volume and an unknowable
 * estimate into `silent` (`SpaceAdviceDto` doc; `space.rs`'s `advise`), so a second
 * veto here would only ever be a place for the UI to disagree about an answer it cannot
 * improve. There is deliberately no third arm to handle — the engine has no
 * "could not check" state to render, because printing one on every disconnected share
 * would train the user past the warning that matters.
 */
export function shouldShowSpaceDialog(advice: SpaceAdviceDto): boolean {
  return advice.type === 'tight';
}
