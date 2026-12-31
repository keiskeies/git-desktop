/**
 * Wire DTOs. Mirrors `core/src/api/mod.rs` exactly (serde camelCase fields,
 * snake_case enum variants). Do not add or reshape fields here: the Rust side is
 * the single source of truth.
 */

import { DEFAULT_RESTORE_DIFF_TABS, DEFAULT_RESTORE_OPEN_TABS } from '../lib/restoreBounds';
import { DEFAULT_MAX_OPEN_REPOS } from '../lib/sessionCapacity';

export const SCHEMA_VERSION = 1;

export interface ApiError {
  code: string;
  messageKey: string;
  context?: string;
  /**
   * The remote the failure is about, when the operation targeted one. Carried across the
   * boundary rather than left for the UI to infer: a repository commonly has several
   * https remotes, and a login dialog that guesses which one failed can save a working
   * credential to the wrong host.
   */
  remote?: string;
  /**
   * The one action the failure dialog may offer (DESIGN 2.10.4 「可执行动作」).
   * Absent means the engine did not recognise the failure: the dialog then shows
   * the generic line plus 「显示详情」 and no button. A recognised failure with no
   * safe fix still sends a descriptor whose `action.type` is
   * `'no_safe_action'`, because "this is what went wrong and nothing here can
   * automate the fix" is different content from the generic fallback — folding
   * the two together would hide the fact that the engine knew.
   */
  recovery?: Recovery | null;
}

/**
 * The button contract behind {@link ApiError.recovery}. `actionKey` and
 * `destructive` come from the engine rather than a UI-side table: the label
 * mapping is pinned by `errorscan`'s coverage test, and destructiveness is a
 * property of the *action*, not of the screen showing it — a caller that adds a
 * new failure surface must not have to remember to re-apply the confirm gate.
 */
export interface Recovery {
  actionKey: string;
  destructive: boolean;
  action: RecoveryAction;
}

/**
 * Which action {@link Recovery} describes. The tag vocabulary is the engine's, so
 * renaming an arm fails `check-bindings` instead of a string match. Only
 * `set_config_and_retry` carries a payload: it is the one arm git's own message
 * parameterises (「启用 core.longpaths」), and every other arm's fix needs either
 * no argument or one the command layer already knows.
 */
export type RecoveryAction =
  /** Recognised, but no single click fixes it: show the message, invent no button. */
  | { type: 'no_safe_action' }
  /** Re-run after the credential dialog. */
  | { type: 'retry_with_authentication' }
  /** Write `setting = value` and re-run the exact command. */
  | { type: 'set_config_and_retry'; setting: string; value: string }
  /** Integrate the remote tip, then push again. */
  | { type: 'pull_then_retry' }
  /** Smart Checkout stash, re-run, restore. */
  | { type: 'stash_then_retry' }
  /** Open the identity dialog. */
  | { type: 'set_identity' }
  /** Open the Manage Remotes dialog. */
  | { type: 'open_remote_setup' }
  /** Jump to the conflict banner. */
  | { type: 'open_conflict_resolution' }
  /** Append this repository to the global `safe.directory`. */
  | { type: 'trust_repository' }
  /** Jump to the in-progress operation notice, where continue and abort both live. */
  | { type: 'open_operation_status' }
  /** Move the blocking untracked files aside and re-run. Always confirmed first. */
  | { type: 'discard_untracked_and_retry' }
  /** Run `git fsck` and show what it reports. */
  | { type: 'run_fsck' }
  /**
   * Open the clone dialog for the damaged repository's remote — the second exit
   * of 「对象损坏」 (2.10.4), offered only after `run_fsck` reported damage.
   * Destructive is false because it touches zero bytes of the damaged directory:
   * local-only objects, diagnostic evidence and the user's trust all stay put.
   */
  | { type: 'clone_from_origin' }
  /**
   * Download the history a shallow clone never fetched. Grouped with `run_fsck`
   * rather than with the `*_then_retry` arms because the download is the whole
   * action: the engine refuses to chain a retry onto it, since one fetch has no
   * bounded cost and the push may still be refused for a reason unrelated to depth.
   */
  | { type: 'fetch_unshallow' }
  /** Open the SSH host-key fingerprint dialog. */
  | { type: 'review_host_key' }
  /** Open the Git LFS guidance panel; installing is never automatic. */
  | { type: 'install_lfs' }
  /**
   * Open the Git settings section that reports the signing program, key and format
   * (2.13.1). A navigation arm like `install_lfs`: the engine never writes signing
   * config by itself, because picking `user.signingkey` for somebody is a guess this
   * lane refuses to make. The 「本次不签名」 half of that design row is not here — the
   * commit panel owns the unsent request and re-runs it with `sign: false`.
   */
  | { type: 'open_signing_settings' }
  /** Re-run the exact command unchanged (the one transient cause: a full disk). */
  | { type: 'retry_same_command' };

export type ChangeKind = 'added' | 'modified' | 'deleted' | 'renamed' | 'type_changed' | 'untracked' | 'conflict';
export type Stage = 'staged' | 'unstaged';

/**
 * Which of git's seven unmerged index states a `conflict` row is in, mirroring
 * `ConflictStateDto`. The seven are git's own, not a UI invention: each is a
 * specific set of index stages, measured in `.tmp/cstate-1212/measured.log`.
 *
 * `git status` prints them as two letters (`UU`, `DU`, …) and as one phrase
 * (`both modified`, `deleted by us`, …). The letters never reach this side — a
 * reader has to know that the first column is the index and the second the
 * worktree, which is a fact about git's output format rather than about their
 * repository — so the UI labels the state from this union (see
 * `conflictStateLabelKey` / `conflictStateHintKey` in `ui/src/lib/conflictStates.ts`).
 */
export type ConflictState =
  | 'both_deleted'
  | 'added_by_us'
  | 'added_by_them'
  | 'deleted_by_them'
  | 'deleted_by_us'
  | 'both_added'
  | 'both_modified';

export interface ChangeDto {
  path: string;
  kind: ChangeKind;
  stage: Stage;
  /**
   * Absent means git printed `-` in numstat (a binary file) or the read lane
   * cannot supply counts. Render nothing then — a `0` reads as "this file does
   * not change", the same lying posture PatchFilePreviewDto documents.
   */
  additions?: number | null;
  deletions?: number | null;
  /**
   * Rename source, present only for a staged `renamed` row. The panel draws `old → new` from
   * it, and the engine commits both sides when the row is selected. Absent means the lane
   * genuinely has no source: a worktree-side rename arrives as a deletion plus an untracked
   * file, and an unstaged edit of an already-renamed file is a plain modification of the new
   * path. Not a missing-data case, so the row must not render a placeholder arrow.
   */
  oldPath?: string | null;
  /**
   * Which unmerged state a `conflict` row is in; absent for every other row and for a
   * conflict the producing lane could not name.
   *
   * This is the row's most actionable fact, and it was invisible until now: `UU` and
   * `DU` both render as one `!` badge, yet their correct resolution is the opposite
   * action (keep a version versus keep the deletion). The label is the UI's job
   * (`conflictStateLabelKey`); the state is the engine's, from git's index.
   */
  conflict?: ConflictState | null;
  /**
   * Whether this row's path can be resolved by **removal** — the engine's answer,
   * computed from the `conflict` state above by the same function the write uses.
   *
   * The menu item must read this rather than test `conflict` itself. The two states
   * that allow removal (`deletedByUs` / `deletedByThem`) and the two that forbid it
   * (`bothModified` / `bothAdded`) look identical in the tree, so a UI table would be
   * one refactor away from offering "delete" on a content conflict — and unlike a
   * wrong label, that action is not undoable by opening the file again. Same
   * one-authority reasoning as the state itself coming from the engine.
   *
   * `false` covers a non-conflict row, a conflict whose state could not be named,
   * and a state the policy refuses; all three mean "no item", so they are not
   * distinguished here. It also does not promise the write will succeed — the write
   * re-checks against the index it is about to modify, so a row that drifted since
   * this snapshot is refused rather than deleted.
   */
  removalAllowed: boolean;
}

export interface StatusDto {
  added: number;
  modified: number;
  deleted: number;
  renamed: number;
  untracked: number;
  conflicted: number;
  total: number;
}

export interface Snapshot {
  schemaVersion: number;
  repoId: string;
  repoRoot: string;
  head?: string | null;
  headBranch?: string | null;
  detached: boolean;
  generation: number;
  status: StatusDto;
  changes: ChangeDto[];
  moduleRoots: string[];
  // Mirrors `Snapshot::shallow` (core/src/api/mod.rs): the repository was
  // cloned/fetched shallow, so history-asserting views disclose the
  // truncation. Required, not optional — a Rust-side cache entry without the
  // field is rejected rather than defaulted, and the mirror must not be more
  // forgiving than the wire or it would hide that fact here.
  shallow: boolean;
}

/**
 * What the pushed `snapshot` event carries (`SnapshotNotice` in
 * `core/src/api/mod.rs`) — DESIGN.md 4.10 「大对象（diff、文件内容）不随事件推：
 * 事件只带 oid / 路径，UI 按需拉取」.
 *
 * The change *list* is deliberately absent: a watcher burst on a large repository
 * would otherwise push N whole change lists through one channel, and the host's
 * frame vault reclaims its **oldest** entry, so the newest notification would be
 * the one silently discarded. Every field here is either an identity or a number
 * the same change set produced, which is what lets the pull that follows be
 * checked rather than trusted: `status.total` is literally the number of rows the
 * pull must return, so there is no second count that could drift against it.
 */
export interface SnapshotNotice {
  repoId: string;
  generation: number;
  head?: string | null;
  headBranch?: string | null;
  detached: boolean;
  status: StatusDto;
  shallow: boolean;
}

/**
 * How one repository's changes are currently detected (`WatchModeDto` in
 * `core/src/api/mod.rs`). A status concern, not a snapshot field: the change list
 * stays correct in every mode, it is only slower to update.
 */
export type WatchMode = 'native' | 'polling' | 'disabled' | 'overflow' | 'parked';

export interface WatchNotice {
  mode: WatchMode;
  /**
   * What the OS reported, for a tooltip and the log only. Engine copy renders no
   * variables, so this is never interpolated into the localised sentence.
   */
  detail?: string | null;
}

export interface WatchStatusEvent {
  repoId: string;
  notice: WatchNotice;
}

/**
 * One repository tab's place in the single-Active model (DESIGN.md 4.7
 * 「任一时刻只有 1 个 Active」). `TabLifecycleDto` in `core/src/api/mod.rs`.
 *
 * `closed` is not a UI-side fact: the engine closes a tab on its own when the tab
 * cap is reached (「超出按 LRU 关闭最久未用的 Suspended 会话」), and the user has to
 * be told their tab went away rather than watch it vanish.
 */
export type TabLifecycle = 'active' | 'suspended' | 'closed';

export interface TabStateDto {
  repoId: string;
  state: TabLifecycle;
}

export interface TabsStateDto {
  tabs: TabStateDto[];
  /**
   * The tab the engine last activated. May name a repository whose own entry in
   * `tabs` says `active` while another repository is also `active`: a tab left
   * behind with a job in flight is deliberately not parked, so the engine keeps
   * its watcher. Two different questions, so one pointer could not carry both.
   */
  active?: string | null;
}

/**
 * Internally tagged union: `{ type: "snapshot", ...SnapshotNotice }`, etc.
 *
 * The `snapshot` arm is a {@link SnapshotNotice}, not a {@link Snapshot}: a pushed
 * event is a notice to re-pull, and the full snapshot only arrives over a command
 * reply (DESIGN.md 4.10 「大对象…不随事件推」). Code that reads `event.changes` is
 * wrong, and the type makes that a compile error rather than an empty pane.
 */
export type ShellEvent =
  | ({ type: 'snapshot' } & SnapshotNotice)
  | ({ type: 'jobProgress' } & JobDto)
  | ({ type: 'watchChanged' } & WatchStatusEvent)
  | ({ type: 'tabChanged' } & TabStateDto);

export interface LogFrontierDto {
  time: number;
  id: string;
}

export interface LogFilterDto {
  user?: string | null;
  text?: string | null;
  hash?: string | null;
  regex?: boolean;
  matchCase?: boolean;
  /** Inclusive lower bound on committer time, epoch seconds (`>` panel). */
  since?: number | null;
  /** Inclusive upper bound on committer time, epoch seconds (`>` panel). */
  until?: number | null;
  /** Repository-relative paths; each matches the path and anything below it. */
  paths?: string[];
  /**
   * Sort ▸ (台账④): the display-order lane for the commit list. Optional because
   * the Rust field is `#[serde(default)]`, so an omitted key means
   * `committer_time` — the order this engine used before ④ existed. It must ride on
   * **every** page request: the log cursor describes the heap it came from, so
   * changing order mid-pagination would overlap or drop rows (D54).
   */
  sort?: LogSortDto;
  /**
   * Graph Options (DESIGN §5.1): walk only the first-parent chain (`parents[0]`
   * of every popped commit). Defaults to false via Rust `#[serde(default)]`.
   */
  firstParent?: boolean;
  /**
   * Graph Options (DESIGN §5.1): hide merge rows (more than one parent) while
   * keeping every parent reachable for the walk. Defaults to false.
   */
  noMerges?: boolean;
}

/**
 * Display order for the commit list (`LogSortDto` in `core/src/api/mod.rs`,
 * mirroring `domain::logwalk::LogSort`). `committer_time` is both the default and
 * the forward-compatible landing spot: an unknown arm degrades to it rather than
 * failing the page, so a newer UI against an older engine still shows a list.
 */
export type LogSortDto = 'author_time' | 'topo' | 'committer_time';

/** Display class of a ref chip; `RefKindDto` in `core/src/api/mod.rs`. */
export type RefKindDto = 'local_branch' | 'current_branch' | 'tag' | 'remote_branch';

export interface RefBadgeDto {
  name: string;
  kind: RefKindDto;
}

export interface CommitDto {
  id: string;
  parents: string[];
  /** Engine-sorted by display priority: current branch, local, tag, remote. */
  refs: RefBadgeDto[];
  summary: string;
  authorName: string;
  authorEmail: string;
  authorTime: number;
  committerName: string;
  committerEmail: string;
  committerTime: number;
  time: number;
  /** True when one of `refs` is the current branch ref. */
  onCurrent: boolean;
}

export type CompareMode = 'threeDots' | 'twoDots';

export interface ComparedFileDto {
  path: string;
  /** Wire values come from `ChangeKindDto` (snake_case). */
  kind: ChangeKind;
}

export interface CompareDto {
  base: string;
  left: string;
  right: string;
  mode: CompareMode;
  commits: CommitDto[];
  files: ComparedFileDto[];
  hasMore: boolean;
  /**
   * Number of commits already returned; pass back as the next cursor.
   * Always present on the wire (the generator appends `| null` to every
   * `f64`, which is a NaN/Infinity artefact of the TS mapping, not a Rust Option).
   */
  next: number;
}

/**
 * A commit against the local checkout (`CompareLocalDto` in
 * `core/src/api/mod.rs`, DESIGN.md 2.14.2 「Compare with Local」).
 *
 * Separate from `CompareDto` because the two relations answer different
 * questions: compare-with-branch has a base to resolve, commits to page through
 * and one diff behind every row, while here the base is the commit that was
 * clicked and the other side is state, not an object with an id.
 */
export interface CompareLocalDto {
  /**
   * The resolved commit id — what every row's diff is against. The request's
   * abbreviation, tag or `HEAD~2` is deliberately not echoed back.
   */
  commit: string;
  /** Subject line of `commit`; empty when its metadata cannot be read. */
  commitSubject: string;
  /** HEAD is detached, so the local side is not any branch's tip. */
  detached: boolean;
  /** Branch HEAD sits on; absent exactly when `detached` or `unbornHead`. */
  branch?: string | null;
  /** HEAD names a branch with no commits yet (fresh `git init`). */
  unbornHead: boolean;
  /**
   * Every path the checkout moved away from `commit`, path-sorted and uncapped:
   * a short list means the commit is close to the checkout, never that rows were
   * dropped. Rows may carry `untracked` or `conflict`, which a commit-to-commit
   * diff cannot produce and which the Commit panel already badges the same way.
   */
  files: ComparedFileDto[];
}

/**
 * Whether the path half of the `>` filter actually constrained a page;
 * `PathFilterDto` in `core/src/api/mod.rs`. `unavailable` means confirmed
 * matches are listed but the list may be shorter than the truth — the UI must
 * not present it as an empty result.
 */
export type PathFilterDto = 'off' | 'applied' | 'unavailable';

export interface LogPageDto {
  commits: CommitDto[];
  frontier: LogFrontierDto[];
  hasMore: boolean;
  /** State of the path filter for exactly this page. */
  pathFilter: PathFilterDto;
  /**
   * True when the scan stopped at the engine's scan bound rather than the
   * frontier, so more matches may sit behind `frontier`. Only reachable with a
   * path filter; offer a continuation instead of claiming the list is finished.
   */
  scanTruncated: boolean;
}

export interface DivergenceDto {
  ahead: number;
  behind: number;
}

export interface UpstreamDto {
  remote: string;
  branch: string;
}

export interface BranchDto {
  name: string;
  id: string;
  isHead: boolean;
  upstream?: UpstreamDto;
  divergence?: DivergenceDto;
}

export interface RemoteGroupDto {
  remote: string;
  branches: BranchDto[];
}

export interface TagDto {
  name: string;
  id: string;
}

export interface BranchTreeDto {
  head?: string | null;
  local: BranchDto[];
  remotes: RemoteGroupDto[];
  tags: TagDto[];
}

export interface ChangedFileDto {
  path: string;
  kind: ChangeKind;
  /**
   * Rename source, present only for a `renamed` row of this commit. The Log details
   * pane lists these rows and the commit Diff header states the provenance from the
   * same read, so the two surfaces can never disagree about whether this commit
   * renamed the file (`core/src/ports/mod.rs` `ChangedFile::old_path`).
   *
   * A `copy` would carry its source here too — the model has no `copied` kind — so
   * label it 「重命名自」 only when `kind === 'renamed'`, or a copy gets a claim of
   * a deletion that never happened.
   */
  oldPath?: string;
}

export interface CommitDetailDto {
  id: string;
  parents: string[];
  tree?: string | null;
  authorName: string;
  authorEmail: string;
  authorTime: number;
  committerName: string;
  committerEmail: string;
  committerTime: number;
  message: string;
  /**
   * Every ref pointing at this commit, in chip display order (Rust
   * `CommitDetailDto::refs`). The row caps its chips; this list is the full set.
   */
  refs: RefBadgeDto[];
  changedFiles: ChangedFileDto[];
}

export type DiffStatus = 'text' | 'binary' | 'oversized' | 'absent' | 'image';
/** Rust LineStatus::as_str(). */
export type DiffLineStatus = 'context' | 'added' | 'removed';

/**
 * The formats `core/src/domain/imagediff.rs` can read *dimensions* from — the
 * set the engine can price before decoding, which is a different question from
 * "what can a browser display". Rust `ImageFormatDto` (snake_case).
 *
 * The UI never sniffs these itself: the engine already read the header to
 * decide whether the pair is previewable, so a second sniffer here would be a
 * second answer to the same question — and the one that runs after the bytes
 * crossed the wire, i.e. too late to refuse them.
 */
export type ImageFormat = 'png' | 'gif' | 'jpeg' | 'webp';

/**
 * One side of an image pair, as *declared by its own header*. Rust
 * `ImageInfoDto`.
 *
 * `width`/`height` are the header's claim, not a decoded measurement, and the
 * difference matters exactly once: the wipe/overlay comparison is offered when
 * these two pairs are equal, because that judgement is then made from the same
 * numbers the engine used to admit the file. Reading `naturalWidth` off a live
 * `<img>` instead would hand a layout decision to the webview's decoder.
 */
export interface ImageInfoDto {
  format: ImageFormat;
  width: number;
  height: number;
  /**
   * Compressed bytes on that side — the number the 1 MiB transfer cap is
   * checked against, so the caption can state it and the viewer can show it
   * before a single byte is fetched.
   */
  bytes: number;
}

/** Rust `ImagePairInfoDto`: present only when `status === 'image'`. */
export interface ImagePairInfoDto {
  base: ImageInfoDto;
  worktree: ImageInfoDto;
}

/**
 * Which side of the pair a byte fetch addresses. Rust `ImageSideDto`
 * (snake_case).
 *
 * The asymmetry the two words hide is the engine's, not this file's: with no
 * `rev`, `base` means HEAD and `worktree` means the file on disk. Anything else
 * passes a revision explicitly — see `imageByteScope` in
 * `ui/src/lib/imageDiff.ts`, the one place that decides which revs to send.
 */
export type ImageSide = 'base' | 'worktree';

export interface FileDiffLineDto {
  leftLine?: number | null;
  rightLine?: number | null;
  status: DiffLineStatus;
  text: string;
}

export interface FileDiffHunkDto {
  leftStart: number;
  leftCount: number;
  rightStart: number;
  rightCount: number;
  lines: FileDiffLineDto[];
}

/**
 * Rust `DiffBaselineDto` (internally tagged, snake_case): which content the left
 * column of a diff was compared against — the header control of DESIGN.md 2.3
 * 「右侧 `Current version` 决定对比基」.
 *
 * A tagged union rather than a nullable revision string because `head`, `index`
 * and "some revision" are three different reads with three different answers,
 * and a `null` would make "the default" and "HEAD specifically" two wire values
 * for one meaning. A fourth baseline (a stash entry, a second worktree) is one
 * new tag here plus one arm in the engine, which is the point of the shape.
 */
export type DiffBaseline =
  /** HEAD ↔ worktree: the pair the change list's rows are computed from. */
  | { type: 'head' }
  /** Index ↔ worktree: what staging more would change. */
  | { type: 'index' }
  /** A user-picked revision ↔ worktree; `spec` is what they typed or picked. */
  | { type: 'revspec'; spec: string };

/**
 * Rust `DiffBaseDto`: the baseline the engine actually answered against.
 *
 * Reported rather than echoed by the caller on purpose — a rebase or a branch
 * move between two refreshes shows up here as a different `resolvedOid`, which is
 * the fact that makes an old line selection untrustworthy. There is no display
 * string: what a HEAD baseline is *called* belongs to the locale catalog
 * (`diff.baseline.*`), not to the engine.
 */
export interface DiffBaseDto {
  baseline: DiffBaseline;
  /**
   * Hex id the baseline resolved to, for the tags that name a commit. Absent for
   * `index` (an index is not an object with an id) and for an unborn HEAD, both
   * of which are states rather than failures — callers must not fabricate one.
   */
  resolvedOid?: string;
}

/**
 * Rust `DiffTargetDto` (internally tagged, camelCase): the read one detached Diff
 * window must open (DESIGN.md 缺口二 「在独立窗口中打开」).
 *
 * One arm per scope, mirroring `store/diffStore.ts`'s `DiffTab` union for the reason
 * that union gives: the four scopes answer different reads and take opposite writes,
 * so a flat bag of optional revisions would let a caller build a
 * `{ commit, stash }` request that no single read answers.
 */
export type DiffTarget =
  /** Worktree ↔ selectable baseline (2.6); the scope where staging applies. */
  | {
      type: 'worktree';
      /** Absent means "freshly opened tab", i.e. `DEFAULT_BASELINE` — not a choice of `head`. */
      baseline?: DiffBaseline;
      /** The ref the user picked, display-only. */
      baselineLabel?: string;
    }
  /** Index ↔ HEAD (2.9.1); the scope where line-unstage applies. */
  | { type: 'staged' }
  /** One file of one commit against its first parent (2.9.5). */
  | { type: 'commit'; commitId: string }
  /** One file of one stash entry (2.14.1). */
  | {
      type: 'stash';
      stashId: string;
      /** The entry's untracked half — a different read, not a different label. */
      untracked: boolean;
      /** Display-only A/M/D badge. */
      changeKind: ChangeKind;
    };

/**
 * Rust `DetachDto`: what 「在独立窗口中打开」 asks a new webview to open.
 *
 * Path and target travel together because a detached window that lost the target
 * shows an empty pane — a window the user did not ask for — and a target with no
 * repository is unrenderable. The engine resolves the path to the same `RepoId` the
 * main window already holds, so detaching costs a second pane rather than a second
 * session (DESIGN.md 4.7).
 */
export interface DetachDto {
  /**
   * Absolute repository path — the same string the `open-path` launch carries, opened
   * through the same handler a folder drop uses.
   *
   * Spelled out next to `path` rather than being called `path`: on this boundary a
   * bare `path` means "repository-relative file", and this payload carries one of
   * each. Which is which has to be readable from the field name, because the two are
   * handed to two different stores one line apart.
   */
  repoPath: string;
  /** Repository-relative path of the one file this pane reads. */
  path: string;
  target: DiffTarget;
}

export interface FileDiffDto {
  status: DiffStatus;
  hunks: FileDiffHunkDto[];
  changeCount: number;
  baseSize?: number;
  worktreeSize?: number;
  /**
   * Line endings of the two columns, measured by the engine from the same
   * bytes the hunks were built from. IDEA prints one over each number column;
   * the two can differ (a CRLF baseline against an LF worktree). Absent means
   * that side had no bytes to measure, never a platform guess.
   */
  baseEol?: EolProfileDto;
  worktreeEol?: EolProfileDto;
  /**
   * Filled only for `status === 'image'`; every other status leaves it absent.
   * Optional rather than required so the field is truthful for the states the
   * engine answers today, and so a reader cannot mistake a default for data.
   */
  image?: ImagePairInfoDto;
  /**
   * The baseline this answer was produced against. Absent for the reads whose
   * baseline is fixed by which command was called (`stagedDiff`, `commitDiff`,
   * `stashDiff`); present for the aimable `diff` read, where the header must
   * state what it compared instead of trusting what was last requested.
   */
  base?: DiffBaseDto;
  /**
   * Content token of the worktree side this answer was computed from
   * (`core/src/api/mod.rs`, DESIGN.md D101). The Diff panel stores it and sends it
   * back as `revertHunks.viewedToken`, which is what lets the engine answer "is the
   * file still the one you clicked in" rather than "is your hunk number in range".
   *
   * Absent when there are no worktree bytes to vouch for (no file, or an oversized
   * side the read gate refused) — the revert lane then weakens to the range check
   * alone and says so through `revert.stale_hunk`, rather than passing quietly.
   */
  worktreeToken?: string;
  /**
   * The path this file had in the base, when the read that produced this answer can
   * prove one: the staged tab (from the staged `renamed` row that already gates the
   * tab) and the commit tab (from this commit's changed-file list). Absent means
   * "no rename fact exists for this comparison" — the worktree tabs never have one
   * (git reports a worktree rename as delete + untracked) and a user-picked revision
   * was never classified as a rename by git.
   *
   * When it is present the left column is that path's content, so a rename with no
   * edit renders zero hunks: the badge and this sentence carry the whole answer, and
   * the empty pane is the truth (the bytes did not change) rather than a fetch that
   * failed. Do not treat a rename's empty diff as a render bug — see the field doc in
   * `core/src/api/mod.rs` for why reading the base at the clicked path would instead
   * render every line as added.
   *
   * The header renders it as `diff.renameFrom`, a sentence of the same shape as the
   * Changes list's `commit.renameFrom` but not the same key: that copy promises
   * 「勾选此行会同时提交改名的两侧」, an action this surface has no row and no
   * checkbox to take, and a header that promises a checkbox it does not have is the
   * claim-vs-content class of bug this project closes at the boundary (DESIGN.md 4.12).
   */
  renameFrom?: string;
  /**
   * Total lines on each side of the compared pair (DESIGN.md 5.4, D216); mirrors
   * `FileDiffDto::left_lines` / `right_lines`. Present exactly when the answer is a
   * text diff — the collapsed-fragment placeholder needs the head/tail gap sizes.
   * Absent means the side had no lines to state (notice or image answer).
   */
  leftLines?: number;
  /** Right (current-side) counterpart of `leftLines`. */
  rightLines?: number;
}

export type WhitespaceStrategy =
  | 'do_not_ignore'
  | 'trim_whitespaces'
  | 'ignore_whitespaces'
  | 'ignore_whitespaces_and_empty_lines'
  | 'ignore_formatting';

export type GroupMode = 'directory' | 'module';
export type IgnoreTarget = 'gitignore' | 'exclude';

export interface AmendOptionsDto {
  keepMessage: boolean;
  keepAuthor: boolean;
  keepCommitter: boolean;
}

export interface CommitAuthorDto {
  name: string;
  email: string;
}

export interface CommitOptionsDto {
  signOff: boolean;
  author?: CommitAuthorDto | null;
  /** `null`/absent follows the global `git.runHooks` setting. */
  runHooks?: boolean | null;
  /**
   * `null`/absent follows the global `git.signCommits` setting; a boolean decides
   * this one commit (2.13.1). Three states for the same reason as `runHooks`: the
   * settings page owns the default, but 「这次不签」 is a decision about a single
   * commit and must not rewrite that default.
   */
  sign?: boolean | null;
  /**
   * D1: paths the user ticked through their STAGED row only. The engine takes the
   * index entry as-is for these paths and never re-stages the working tree, so an
   * `MM a.txt` commit carries only the staged half and the unstaged change survives.
   * Absent = the legacy "stage every selected path first" semantics.
   */
  stagedOnly?: string[] | null;
}

export interface CommitResultDto {
  id: string;
}

export type PushStatus = 'pushed' | 'skipped_no_upstream' | 'failed';

export interface PushHintDto {
  remote?: string;
  branch: string;
}

export interface CommitAndPushResultDto {
  commit: CommitResultDto;
  push: PushStatus;
  pushHint?: PushHintDto;
  pushError?: ApiError;
}

/**
 * Pre-commit line-ending verdict (DESIGN.md 2.10.4 「CRLF 警告」). Tagged union
 * because "the guard is off" and "the repository config is unreadable" are not
 * failures and are not an all-clear either — rendering either as `assessed` with an
 * empty list would claim a check that never ran.
 */
export type EolAssessmentDto =
  | { type: 'suppressed' }
  | { type: 'unusable'; key: string; raw: string }
  | {
      type: 'assessed';
      policy: EolPolicyDto;
      flagged: EolFlaggedDto[];
      unreadable: EolUnreadableDto[];
      blocksCommit: boolean;
    };

/** The four inputs the plan was resolved from, as i18n keys (read-only echo of config). */
export interface EolPolicyDto {
  autoCrlfKey: string;
  coreEolKey: string;
  safecrlfKey: string;
  platformKey: string;
}

export interface EolFlaggedDto {
  path: string;
  direction: EolDirectionDto;
  profile: EolProfileDto;
}

/** Structural rather than a key: the dialog branches on the direction. */
export type EolDirectionDto = 'crlf_to_lf' | 'lf_to_crlf';

/** Line endings the file actually has, for the dialog's badge. */
export type EolProfileDto = 'empty' | 'crlf' | 'lf' | 'mixed' | 'lone_cr';

/**
 * Pre-commit disk-space advice (DESIGN.md 2.10.3 「预检提示，避免半途失败」, D119).
 *
 * Two arms where {@link EolAssessmentDto} has three, and the asymmetry is deliberate:
 * the line-ending dialog *displays a verdict*, so "not checked" must stay separate from
 * "checked, clean" (D32). This one displays nothing in the negative case, and
 * "could not read your volume" is not something the user can fix — a notice firing in
 * every repository on a disconnected share trains the user to dismiss the one message
 * that is worth reading. The engine therefore folds negligible, unknowable and
 * unanswered-probe into `silent`, keeping them distinct only at the policy layer.
 *
 * Bytes are raw numbers with the unit in the field name so the screen can use the app's
 * single byte formatter (`lib/diffLayout.ts`'s `formatSize`); a second formatter in the
 * engine would round independently of the number the user checks in their disk tool.
 *
 * `volume` names *which* disk `freeBytes` was read from. A commit can write to two
 * different volumes — the object store is redirectable (`GIT_DIR`, linked worktrees,
 * submodules) — and "clean up space" without a drive name sends the user to whichever
 * folder they happen to have open.
 */
export type SpaceAdviceDto =
  | { type: 'silent' }
  | { type: 'tight'; neededBytes: number; freeBytes: number; volume: SpaceVolumeDto };

/** Which part of the repository lives on the volume that was priced. */
export type SpaceVolumeDto = 'store' | 'worktree';

export interface EolUnreadableDto {
  path: string;
  reason: EolUnreadableReasonDto;
}

/** Each cause needs a different remedy, so a single "unknown" would be unusable. */
export type EolUnreadableReasonDto = 'attributes_unknown' | 'missing' | 'too_large' | 'io';

/** Answer to 「修复并提交」: which files were rewritten and which were not. */
export interface EolFixDto {
  fixed: string[];
  skipped: EolUnreadableDto[];
}

export interface RecentMessagesDto {
  messages: string[];
}

export interface RollbackResultDto {
  trackedCount: number;
  addedCount: number;
}

export interface IgnoreResultDto {
  written: number;
  target: string;
}

/** The rule that hid a path; every field is absent when git reported no source. */
export interface IgnoreRuleDto {
  file?: string | null;
  line?: number | null;
  pattern?: string | null;
}

/** One ignored path. `directory` marks a collapsed folder (5.3). */
/** Why a path stops a checkout (DESIGN.md 2.10.4). */
export type BlockReasonDto = 'local_changes' | 'untracked' | 'staged_removal';

export interface BlockedPathDto {
  path: string;
  reason: BlockReasonDto;
}

/**
 * A refusal split by reason, counted before the cap. Mirrors
 * `core::api::BlockCountsDto`.
 *
 * These are the numbers the dialog's footer must be built from rather than the
 * `blocked` window: the engine sorts the mixed reasons together and cuts that
 * window at `MAX_BLOCKED_PATHS`, so a hundred local changes can push every
 * untracked row out of it. A footer keyed on the window would then offer
 * 「丢弃并切换」— a delete for work D123 forbids deleting here—and withhold 「改名」,
 * the only exit those files have. The engine refuses the stash verb on these same
 * counts, so the button and the guard agree.
 */
export interface BlockCountsDto {
  localChanges: number;
  untracked: number;
  stagedRemoval: number;
}

/**
 * The paths a checkout would overwrite. `blocked` is capped by the engine
 * (domain::checkout::MAX_BLOCKED_PATHS) while `blockedCount` stays the true
 * total, so `truncated` tells the dialog to say "and N more" rather than
 * implying the list is complete. `byReason` is the pre-cap split the footer rule
 * reads — see {@link BlockCountsDto}.
 */
export interface CheckoutBlockedDto {
  blocked: BlockedPathDto[];
  blockedCount: number;
  byReason: BlockCountsDto;
  truncated: boolean;
}

/**
 * Checkout result (2.10.4): a refusal is a value, not an error, because the
 * engine declined to act for a reason the UI can act on.
 */
export type CheckoutOutcomeDto =
  | {
      type: 'switched';
      snapshot: Snapshot;
      /**
       * Paths whose parked work came back in conflict after a Smart Checkout
       * (2.10.4). The switch itself succeeded - those paths carry conflict
       * markers and the stash entry was kept, so nothing is lost. Only the
       * stash lane parks work, and the engine omits an empty list, hence the
       * optionality: absent means "restored cleanly, or nothing was parked".
       */
      restoreConflicts?: string[];
    }
  | { type: 'blocked'; plan: CheckoutBlockedDto };

/**
 * The blockers one checkout 「改名」 would move, re-read when the dialog asks
 * (DESIGN.md 2.10.4 「未跟踪文件将被覆盖」 / D123). Mirrors `core::api::CheckoutRenameBlockersDto`.
 *
 * Its own type rather than {@link StashBlockersDto} even though the four fields match:
 * a stash refusal is blocked *only* by untracked files, so there `paths` is the whole
 * blockade, while a checkout refusal mixes the reasons of {@link BlockReasonDto} and
 * 「改名」 can only ever move the untracked half — renaming away a locally modified
 * tracked file would read back as a deleted file in the changed list. A shared type
 * would have to give `paths` two meanings in one place.
 *
 * An all-zero answer is good news, not an error: the tree cleared itself, so a plain
 * retry now works.
 */
export interface CheckoutRenameBlockersDto {
  /** Untracked blockers, sorted, capped by the engine under the plan's own cut rule. */
  paths: string[];
  /** True total before the cap, so a short list is never read as a complete one. */
  pathCount: number;
  truncated: boolean;
  /**
   * The blockers whose destination name is free — exactly the renames the write would
   * perform if it ran now. This is the only list a confirmation may count: `paths`
   * includes rows with no free name, and on a truncated refusal the unlisted blockers
   * were never probed at all, so they are neither movable nor stuck.
   */
  movablePaths: string[];
  /** The rows in `paths` with no free name, same order — the files to make room for. */
  stuckPaths: string[];
}

/**
 * One file the checkout 「改名」 moved aside, under the name it now has. Both halves
 * travel because a moved-aside file reads as ordinary untracked work afterwards: the
 * new name is the evidence nothing was deleted, which is the whole reason 2.10.4 offers
 * 改名 where D123 forbids a delete.
 */
export interface CheckoutRenamedDto {
  from: string;
  to: string;
}

/**
 * Result of 「改名」 then the refused switch, as one command (2.10.4 / D123). One command
 * because it is one decision: the rename alone is never what the user wanted, and two
 * calls could switch after a partial rename with no record of what moved.
 */
export interface CheckoutRenameSwitchDto {
  /** What actually moved, in rename order; empty when the blockers cleared themselves. */
  renamed: CheckoutRenamedDto[];
  /**
   * Carried whole rather than flattened, so a second refusal — something new in the way,
   * a blocker 改名 could not clear, or local changes it was never about — arrives as the
   * same {@link CheckoutOutcomeDto} arm the plain switch produces, with its own fresh list.
   */
  outcome: CheckoutOutcomeDto;
}

/**
 * Outcome of one 「取得此版本」 request (DESIGN.md 2.12 file history), mirroring
 * `core::api::RestoreOutcomeDto` branch for branch. Every engine branch rides the
 * wire because each one gets a different dialog: a no-op notice, a per-path
 * unusable list, a hard refusal, the stash confirmation, or the done counts.
 * Copy arrives as message keys only - `restore.*` for engine sentences, screen
 * copy in the `fileHistory` namespace.
 */
export type RestoreOutcomeDto =
  /** Nothing selected; nothing was touched. */
  | { type: 'empty_selection' }
  /** Paths the commit cannot answer: absent vs. held-as-not-a-file. */
  | { type: 'unusable'; missing: string[]; notFiles: string[] }
  /** Write refused before it started; every listed path shares the reason key. */
  | { type: 'refused'; reasonKey: string; paths: string[] }
  /** The write would replace local work; `blocked` is capped, `blockedCount` true. */
  | {
      type: 'needs_confirmation';
      paths: string[];
      blocked: BlockedPathDto[];
      blockedCount: number;
      truncated: boolean;
      creates: string[];
    }
  /** The write ran; numbers quote the engine's plan, plus the safety copy it named. */
  | {
      type: 'done';
      written: number;
      creates: string[];
      stashed: boolean;
      stashMessage?: string | null;
    };

/**
 * One HEAD-line range, mirroring `core::api::hunk_revert::RevertRegionDto`
 * (DESIGN.md D101). Spelled the way the hunk header spells it - 1-based
 * `start`, `count` 0 for a pure insertion - so the confirmation dialog can
 * re-quote the `@@ -N,M @@` numbers the user actually read instead of asking
 * them to convert a 0-based span in their head.
 */
export interface RevertRegionDto {
  start: number;
  count: number;
}

/**
 * One capped region list with the true count beside it
 * (`core::api::hunk_revert::RevertRegionListDto`).
 *
 * `truncated` arrives precomputed rather than being derived here: the whole
 * point of the flag is that a truncation must never be hidden, and an
 * off-by-one in a webview comparison is exactly how that happens. `total` is
 * the number the dialog quotes when it says "…and 143 more".
 */
export interface RevertRegionListDto {
  regions: RevertRegionDto[];
  total: number;
  truncated: boolean;
}

/**
 * The region facts both the 「可能覆盖暂存更改」 question and the finished write's
 * result line quote (`core::api::hunk_revert::RevertRegionsDto`).
 *
 * One type for both because the confirmed second call repeats the same warning
 * in its result line ("the staged work in these ranges still stands").
 */
export interface RevertRegionsDto {
  /** HEAD-side ranges being reverted (the selected hunks), sorted by start. */
  revertRegions: RevertRegionListDto;
  /** HEAD-side ranges where the index already differs from HEAD. */
  stagedRegions: RevertRegionListDto;
  /** The overlapping subset - the reason the engine asked. */
  overlappingStaged: RevertRegionListDto;
  /** Every hunk was selected, so the file became HEAD verbatim. Index still untouched. */
  fullRevert: boolean;
}

/**
 * Outcome of one 「还原此 Hunk」 request, mirroring
 * `core::api::hunk_revert::RevertOutcomeDto` branch for branch (DESIGN.md D101).
 *
 * Only `needs_confirmation` and `done` arrive as values; every refusal arm
 * arrives as an error frame carrying the same key, which is how the hunk lanes
 * already report `stage.unmerged_path` and `stage.stale_selection`. They are
 * still declared here because the mirror is the wire contract, not the happy
 * path - and because the UI's switch over the two data-carrying arms has to be
 * exhaustive to be honest about the ones it cannot receive.
 */
export type RevertOutcomeDto =
  /** Nothing selected; nothing touched. Reaching it means a keyboard path lost the selection. */
  | { type: 'empty_selection' }
  /** A state where the write must not run whatever the user answers; `reasonKey` is `revert.*`. */
  | { type: 'refused'; reasonKey: string; path: string }
  /** A clicked hunk index is outside the recomputed HEAD-vs-worktree diff. */
  | { type: 'stale'; requested: number; present: number }
  /** The file is no longer the bytes the panel drew its hunks from; refresh, then act again. */
  | { type: 'stale_view' }
  /** The write would have produced the bytes already there - reported, never folded into success. */
  | { type: 'changed_nothing' }
  /** Nothing written; the overlapping-staged regions are what the user is being asked to accept. */
  | ({ type: 'needs_confirmation' } & RevertRegionsDto)
  /** The write ran. `revertedHunks` is the engine's plan count. */
  | { type: 'done'; revertedHunks: number; regions: RevertRegionsDto };

export interface IgnoredFileDto {
  path: string;
  directory: boolean;
  rule: IgnoreRuleDto;
}

/** `listIgnored` result; `truncated` means the engine dropped rows beyond the cap. */
export interface IgnoredListDto {
  entries: IgnoredFileDto[];
  truncated: boolean;
}

/**
 * One addressable ignore file with its body (DESIGN.md 2.11.1 「编辑入口」).
 *
 * `address` is the engine's canonical spelling of the file the editor was
 * opened on, and a save echoes it back unchanged: the parser on the other side
 * refuses absolute spellings, which is what keeps the global `core.excludesFile`
 * out of this lane rather than silently editing it (gap ④). `token` is the
 * staleness token — the blob hash of exactly the bytes behind `body`, `null`
 * when the file does not exist yet — and the save passes it back so the engine
 * can refuse to overwrite rules someone else changed (and, for a body the lossy
 * read could not round-trip, refuse at all).
 */
export interface IgnoreFileDto {
  address: string;
  exists: boolean;
  body: string;
  token: string | null;
}

// ---------------------------------------------------------------------------
// Inline editor (DESIGN.md 2.3 「✎ 编辑（不支持则回退外部编辑器）」)
// ---------------------------------------------------------------------------

/**
 * What a save must do about the break between lines. A choice the panel exposes,
 * seeded from `policy` on the read answer: 「保持原样」keeps a mixed file mixed,
 * the other two values are the normalization the user asks for by name.
 */
export type EditTerminatorDto = 'lf' | 'crlf' | 'preserve';

/** What a save must do about the byte after the last line. */
export type EditFinalNewlineDto = 'preserve' | 'add' | 'remove';

/**
 * Why the editor will not open or overwrite a path (DESIGN.md 2.3's 「不支持则回退
 * 外部编辑器」). Every member is an expected outcome of an ordinary click, so it
 * arrives as an answer and the panel offers the external editor rather than
 * reporting a fault. `too_large` carries both numbers because the sentence has to
 * name the size it found and the budget it checked, and a budget re-declared in
 * TypeScript would be a second source of truth for `LARGE_FILE_BYTES`.
 * `nothing_to_write` and `lone_break` describe the submission rather than the
 * file, and ride here anyway because the panel's next step is the same.
 */
export type EditRefuseDto =
  | { type: 'not_text' }
  | { type: 'not_utf8' }
  | { type: 'too_large'; bytes: number; maxBytes: number }
  | { type: 'lone_cr' }
  | { type: 'not_file' }
  | { type: 'stale' }
  | { type: 'nothing_to_write' }
  | { type: 'lone_break' };

/**
 * Answer to "open this file in the inline editor". Two arms rather than one
 * struct of optionals so an editor cannot render an empty body for a path it
 * never read. `body` is exact file content: the engine refused anything that is
 * not valid UTF-8 before this value existed, so a save can write it back without
 * a lossy conversion in the path. `bom`, `eol` and `finalNewline` are the facts a
 * textarea structurally cannot carry and a save must echo back; `policy` is the
 * engine's own reading of `eol`, shipped so the 「adopt the file's convention,
 * except in a mixed file」 rule has one home. `token` is the staleness token — the
 * blob hash of exactly the bytes behind `body`, `null` for a file that does not
 * exist yet (create-on-save).
 */
export type WorktreeFileReadDto =
  | {
      type: 'ready';
      path: string;
      exists: boolean;
      body: string;
      bom: boolean;
      eol: EolProfileDto;
      finalNewline: boolean;
      lineCount: number;
      policy: EditTerminatorDto;
      token: string | null;
    }
  | { type: 'refuse'; path: string; reason: EditRefuseDto };

/**
 * Answer to "save this file". `saved` reports the facts of the bytes actually
 * written instead of echoing the request, so a line-ending normalization reseeds
 * the panel from the engine's numbers; `writtenBytes` is carried because BOM and
 * the terminator policy both change the count and the textarea cannot derive it.
 */
export type WorktreeFileSaveDto =
  | {
      type: 'saved';
      path: string;
      token: string;
      lineCount: number;
      finalNewline: boolean;
      eol: EolProfileDto;
      writtenBytes: number;
    }
  | { type: 'refuse'; path: string; reason: EditRefuseDto };

export interface OpenRepositoryResultDto {
  repoId: string;
  snapshot: Snapshot;
  /**
   * The watch decision made while opening. The mode is reported here as well as
   * through `ShellEvent.watchChanged` because the event is emitted during `open`,
   * before a late-attaching window could have subscribed.
   */
  watch: WatchNotice;
}

// ---------------------------------------------------------------------------
// M4 DTOs — mirrors `core/src/api/advanced.rs`
// ---------------------------------------------------------------------------

export type PullStrategy = 'merge' | 'rebase' | 'reset';

export interface PullOptions {
  strategy: PullStrategy;
  ffOnly: boolean;
  noFf: boolean;
  squash: boolean;
  /**
   * Stop after the merge instead of creating the merge commit, so the merged result
   * lands staged and the user commits it themselves. Merge-only: the engine refuses the
   * flag for the other strategies because git silently ignores it there. Off by default —
   * an update a user never configured must still be an update.
   */
  noCommit: boolean;
  /**
   * `null`/absent follows the global `git.runHooks` setting (resolved by the router);
   * `false` skips this run's merge-commit hooks. The skip is partial: git bypasses
   * `pre-merge-commit` and `commit-msg` but a failing `prepare-commit-msg` still fires.
   */
  runHooks?: boolean | null;
}

/**
 * What one inbound run's merge engine resolved without help
 * (DESIGN.md 2.10.1 「已自动合并 N 个文件」, 「自动合并 3，冲突 2」).
 *
 * The count is a *partition* with {@link PullResultDto.conflicts}: a file git left
 * conflicted is never also counted here, so `count + conflicts` is the number of files
 * the run touched. It is measured, not estimated — see the probe evidence on
 * `merge_tally` in `core/src/domain/sync.rs`.
 */
export interface AutoMergeDto {
  /** Files the merge engine resolved on its own, conflicts excluded. */
  count: number;
  /** Paths behind the count, capped and sorted; the 「查看」 list. */
  paths: string[];
  /** `true` when `paths` is a prefix rather than everything (D34). */
  truncated: boolean;
}

/**
 * The commits one inbound run integrated (DESIGN.md 2.10.1 「更新后在 Log 顶部显示
 * incoming 摘要」).
 *
 * Both endpoints are commit ids rather than a list of them on purpose: the strip's
 * sentence is one count, and 「查看」 has to page the very same range, so carrying the
 * pair keeps the number and the list one answer. The pair is exactly what the compare
 * dialog's two-dot mode takes — `left` = `base`, `right` = `tip` — which is why
 * `base` stays the pre-run HEAD even when a rebase moved it (the direction of the
 * range is what the count means; swapping the two would flip it).
 *
 * `count` includes merge commits, matching what the Log draws and 「查看」 lists
 * (measured against `git rev-list --count` on a range whose tip is a merge); a strip
 * that promised 3 and listed 2 would be a different kind of wrong than one that said 0.
 */
export interface IncomingRangeDto {
  /** HEAD before the run, hex. */
  base: string;
  /** The commit the run integrated, hex. */
  tip: string;
  /**
   * Commits reachable from {@link tip} and not from {@link base}. Always at least 1:
   * the engine withholds the whole summary when nothing arrived, so a zero here would
   * mean the wire lied rather than "nothing came in".
   */
  count: number;
  /**
   * The full ref name the run integrated (e.g. `refs/remotes/origin/main`), when the
   * sync lane named one. This is the ref whose commit became {@link tip}, not the
   * branch's configured upstream — the two disagree after `git pull origin topic`, and
   * a strip that credited the upstream would name the wrong source (DESIGN.md 4.12: one
   * state, one sentence). `null` renders a source-less sentence: the update happened,
   * only its origin is unknown.
   */
  sourceRef: string | null;
}

export interface PullResultDto {
  snapshot: Snapshot;
  conflicts: number;
  /**
   * `null` when the engine could not tell, which is not the same sentence as a
   * `count` of 0: render nothing rather than 「已自动合并 0 个文件」.
   */
  autoMerge: AutoMergeDto | null;
  /**
   * What to show above the Log after this run. `null` renders no strip at all:
   * it covers "the lane could not name what it merged", "that ref no longer
   * resolves", an unborn HEAD, and a run that integrated a range of zero commits
   * — four different reasons whose one shared correct rendering is silence
   * (D34: an absent number must never be drawn as a confident 0).
   */
  incoming: IncomingRangeDto | null;
  /**
   * The run left a merge waiting for its commit. Read after the command from the same
   * operation flags the conflict banner uses, because nothing else separates the two legs:
   * with {@link PullOptions.noCommit} the merge resolved every file and stopped short of the
   * commit, and every other reading of the repository is also true of a merge that committed.
   * Without it, the summary of a run the user deliberately paused says 「更新完成」 while the
   * banner below it says a merge is in progress. Covers the withheld commit and a conflicted
   * stop alike; a failed engine-side read reports false.
   */
  mergePending: boolean;
}

/* ---------------- Update Project (DESIGN.md 2.9.7) -------------------------
 * Mirrors `core/src/domain/update.rs` and the four Update types in
 * `core/src/api/advanced.rs`. Both files are inputs to `check-bindings` now:
 * the preview payload is a *domain* type, and a domain mirror that lives
 * nowhere is a wire type this gate cannot defend — which is how
 * {@link HostKeyProbeDto} ended up hand-mirrored here too.
 */

/**
 * Why the cleanup half skipped one branch, or why the delete refused. Per-branch
 * by contract: a refusal list that names nothing is indistinguishable from
 * "nothing to do", and `deleteFailed` keeps git's own message key because "not
 * fully merged" and "used by another worktree" have different fixes.
 */
export type UpdateCleanupSkipDto =
  /** On the repository's (or the per-repo override's) protected list (2.10.4). */
  | { type: 'protected' }
  /** Checked out in this worktree, so `branch -d` refuses outright. */
  | { type: 'current' }
  /** The delete refused; `reason` is the engine message key of that refusal. */
  | { type: 'deleteFailed'; reason: string };

/** One branch the cleanup half touched, either way. */
export interface UpdateCleanupEntryDto {
  branch: string;
  /**
   * The stale remote-tracking reference it tracked, when the branch had an
   * upstream at planning time. `null` is a real answer — the row came from a ref
   * the user hand-picked whose upstream was already unconfigured by the time the
   * delete ran — not a missing value.
   */
  upstream: string | null;
  /** `null` when the branch was deleted; otherwise why it was skipped. */
  skip: UpdateCleanupSkipDto | null;
}

/** What the cleanup half did. Absent from {@link UpdateResultDto} when it had nothing to do. */
export interface UpdateCleanupDto {
  deleted: string[];
  skipped: UpdateCleanupEntryDto[];
  /** Remote-tracking references the prune removed. */
  pruned: string[];
  /**
   * Branches whose upstream was removed by *this* run's prune rather than an
   * earlier fetch, i.e. branches not yet eligible when the preview ran. The
   * honest half of "the preview may have been short": the dialog still holds its
   * own preview, so it is the only party that can say whether the user saw the
   * row. Without it the summary could read "deleted 3" after a dialog that
   * offered 2.
   */
  newlyGone: string[];
  /**
   * Why the prune half could not answer, as an engine message key. Travels inside
   * a success payload because the update already landed by the time this runs: a
   * prune that fails on the network must not turn an update that happened into a
   * red failure.
   */
  pruneError: string | null;
}

/** One cleanup candidate: a local branch whose remote-tracking branch is gone. */
export interface UpdateCandidateDto {
  branch: string;
  upstream: string;
  /**
   * Whether the protected list refuses a delete *right now*. Advisory — the
   * delete lane re-checks, because settings can change between preview and
   * update — but it lets the dialog disable the row with a reason instead of
   * letting the user tick it and read a refusal afterwards.
   */
  protectedRefused: boolean;
  /** The checked-out branch. Rendered disabled rather than hidden, per 2.10.4 的「列表解释自己的缺口」. */
  isCurrent: boolean;
}

/**
 * The answer to the two Update Project questions, computed by the engine before
 * the user decides anything. An owned payload rather than something the dialog
 * re-derives from the change tree, so the checkbox labels, the `(origin/feature)`
 * hints and the eventual deletes cannot drift into three different answers (D34).
 */
export interface UpdatePreviewDto {
  /** False when the worktree has no changes at all, so no entry would ever be created. */
  willStash: boolean;
  /**
   * Changes the stash would park. Untracked files are NOT parked (same decision
   * as Smart Checkout), which is why {@link untracked} travels beside it rather
   * than inside it — a checkbox described as covering more than it does is the
   * one lie this dialog cannot tell.
   */
  localChanges: number;
  untracked: number;
  candidates: UpdateCandidateDto[];
  /** Remote-tracking refs a prune *would* remove (dry-run half of the prune lane). */
  wouldPrune: string[];
  /**
   * Why the prune half has no answer, as an engine message key. A refused dry-run
   * returns *no lines at all* — the same bytes as "nothing is stale" — so an empty
   * {@link wouldPrune} means two opposite things unless this says which one
   * happened.
   */
  pruneError: string | null;
  /** {@link candidates} before the engine's cap shortened it (D34: truncation stays honest). */
  candidateTotal: number;
  truncated: boolean;
}

/**
 * How the 「是否清理已删除分支」half was answered. A mode rather than a bool
 * because the dialog lets rows be unticked and the engine has to know whether an
 * unticked row means "not this one" or "I could not see them all". There is
 * deliberately no allow-list arm: past the candidate cap, an allow-list cannot
 * express "all of them", so the cap would decide what gets destroyed. This shape
 * lets the user only ever *narrow* the engine's rule.
 */
export type UpdateCleanModeDto =
  /** Leave every branch alone. The default: D48 keeps the destructive tier behind a visible click. */
  | { type: 'off' }
  /**
   * Delete every local branch whose remote-tracking branch is gone, except the
   * names in `except` — local branch names, the same strings
   * {@link UpdateCandidateDto} carried to the dialog.
   */
  | { type: 'allGone'; except: string[] };

/** One Update Project run, as the dialog answered it. */
export interface UpdateOptionsDto {
  /** Strategy and merge flags for the inbound half — Update Project *is* a pull plus two questions. */
  pull: PullOptions;
  /**
   * Park tracked local changes before the pull and bring them back after. Default
   * off: parking moves uncommitted work somewhere the user cannot see.
   */
  stashChanges: boolean;
  clean: UpdateCleanModeDto;
}

/**
 * What an Update Project run did.
 *
 * A failed *update* is not modelled here — both failure legs leave a state the
 * user has to act on, so they arrive as `ApiError`s carrying the stash selector.
 * A failed *restore after a landed update* is the mirror image and IS here: the
 * refs really moved and the work is safe in a named stash entry, so the summary
 * has to be able to say "updated, but your changes are still in the stash".
 */
export interface UpdateResultDto {
  snapshot: Snapshot;
  /** Conflicts after the update: inbound merge/rebase, restore, or already present. */
  conflicts: number;
  /**
   * What the inbound half merged, counted before the parked work was restored —
   * restoring first would fold the user's own parked files into the tally, because
   * the index leg cannot tell a restaged file from a merged one. `null` when the
   * engine could not tell, which is not a count of 0.
   */
  autoMerge: AutoMergeDto | null;
  /**
   * The inbound half's Log strip, same value a plain pull of these options would
   * have carried — Update Project's other halves (the park and the cleanup) are
   * not incoming commits. Counted before the restore and the cleanup, because
   * both change the repository afterwards and the cleanup prunes refs.
   */
  incoming: IncomingRangeDto | null;
  /** Whether local work was parked. False for a clean worktree, for "did not ask", and for a stash git never created. */
  stashed: boolean;
  /**
   * The park succeeded but the pop did not, so the work is still in the stash
   * list. A flag rather than inferred from {@link stashed} plus an empty
   * {@link restoreConflicts}: git can refuse to pop for a non-conflict reason, and
   * a UI that inferred "the entry is gone" would tell the user their work was
   * applied when it was not.
   */
  stashFailed: boolean;
  /**
   * Why the restore failed, when it did — the same code/key/context/recovery the
   * error leg would have carried, so one renderer covers both. `null` whenever
   * {@link stashFailed} is false.
   */
  stashError: ApiError | null;
  /**
   * Paths the *restore* turned conflicted, never paths already conflicted on
   * arrival. Non-empty means the entry is still in the stash list.
   */
  restoreConflicts: string[];
  /** What the cleanup half did: `null` when it was not asked for *or* had nothing to do. */
  cleanup: UpdateCleanupDto | null;
  /**
   * Whether the *inbound* half left a merge waiting for its commit — same meaning as
   * {@link PullResultDto.mergePending}. Read before the restore and before the cleanup,
   * like the tally: the flag is about the inbound half, and `stash pop` can itself
   * conflict, which the {@link restoreConflicts} leg reports on its own.
   */
  mergePending: boolean;
}

/**
 * The preview response. Wraps the domain preview with the snapshot the counts were
 * read from: the dialog shows {@link UpdatePreviewDto.localChanges} next to the
 * checkbox, so those numbers must come from one read, not from a status the shell
 * happens to already hold.
 */
export interface UpdatePreviewResultDto {
  snapshot: Snapshot;
  preview: UpdatePreviewDto;
}

/** One remote a fetch could not update; `messageKey` says why (auth vs. transport). */
export interface FailedRemoteDto {
  remote: string;
  messageKey: string;
}

/**
 * What a fetch actually did. `summaryKey` is chosen by the engine — never by a success
 * flag here — so a partial or interrupted fetch cannot be rendered as an unqualified
 * "done". `remaining` is separate from `failed` because nothing is known to be wrong with
 * a remote the run never contacted; the UI must not offer a login for it.
 */
export interface FetchResultDto {
  snapshot: Snapshot;
  summaryKey: string;
  failed: FailedRemoteDto[];
  remaining: string[];
}

export type TagPushMode = 'none' | 'all' | 'current_branch';

export interface PushOptionsDto {
  remote: string | null;
  branch: string;
  setUpstream: boolean;
  forceWithLease: boolean;
  tags: TagPushMode;
  upToHere?: string | null;
  remoteBranch?: string | null;
}

export interface PushPreviewDto {
  commits: CommitDto[];
  hasMore: boolean;
}

export type StageLineSide = 'left' | 'right';

export interface StageLineDto {
  side: StageLineSide;
  line: number;
}

/**
 * 3-way staging (DESIGN.md 2.11.2 「Compare HEAD, Staged and Local Versions」, the
 * row-level advance over the line-level `stageLines` / `unstageLines` above).
 *
 * The three columns are the same three versions every other staging read in this
 * project already speaks: `base` = HEAD, `staged` = index, `local` = worktree. They
 * travel as **line text without terminators**, exactly like `FileDiffHunkDto`'s
 * rows, because a byte-offset contract would put a second copy of the engine's
 * line-framing rules in the UI (D32).
 *
 * Kept in this file rather than derived from `bindings.ts` for the same reason as
 * every other type here: `check-bindings` can only mirror what is declared here, so
 * a wire type that lives anywhere else is a type this gate cannot defend.
 */

/** Which version a middle-column starting point is taken from. */
export type ThreeWayVersionDto = 'base' | 'staged' | 'local';

/**
 * How one region of the file relates across the three versions, named by *change*
 * rather than by lifecycle: an "added file" is not observable on content — it is
 * exactly "empty base, both sides changed" — so a lifecycle name would promise a
 * fact the bytes cannot prove.
 */
export type ThreeWayRegionKindDto = 'stable' | 'changed_staged' | 'changed_local' | 'both_same' | 'both_changed';

/**
 * Why the read produced no partition. Every arm is a shape the three panes cannot
 * render as rows; `tooLargeToAlign` is deliberately absent because that one is not a
 * refusal — it rides on {@link ThreeWayReadDto} alongside the fallback notice.
 *
 * The same five strings are also the write lane's error keys
 * (`staging.threeway.*`): one sentence per shape, whether it arrives as a banner or
 * as a rejection.
 */
export type ThreeWayUnavailableDto = 'no_head' | 'unmerged' | 'gitlink' | 'binary' | 'oversized';

/**
 * What the middle column shows before the user decides — engine policy, not a
 * default the UI picks.
 *
 * Tagged rather than `{ keepStaged: boolean; text?: string[] }` so a
 * `{keepStaged, text}` payload cannot deserialise and leave the UI choosing which
 * field wins. `keep_staged` carries no text precisely because a per-region reset must
 * not rewrite bytes that never changed.
 */
export type ThreeWayInitialMiddleDto =
  | { type: 'keep_staged' }
  | { type: 'take_local' }
  | { type: 'provide'; version: ThreeWayVersionDto; lines: string[] };

/**
 * One region of the partition: the smallest unit the user can decide about, and the
 * unit the write is addressed by.
 *
 * All three sides are always shipped, including for a `stable` region. The panes are
 * read side by side, so a withheld column renders as an empty column — "this side is
 * empty" is a different claim from "not sent", and withholding saves one row.
 */
export interface ThreeWayRegionDto {
  /**
   * Position in the partition, and the address the write keys decisions to: a
   * missing entry means "this region, unchanged". A stable address, not a display
   * ordinal — see {@link ThreeWayChoiceDto} for why the write carries no index field.
   */
  index: number;
  kind: ThreeWayRegionKindDto;
  /** What a whole-file `git add` would *not* have produced. */
  staged: string[];
  base: string[];
  local: string[];
  initialMiddle: ThreeWayInitialMiddleDto;
}

/**
 * Whether each side ends with a newline — the 「\ No newline at end of file」 fact.
 *
 * Whole-file, not per-region: only a side's final line can lack a terminator, so a
 * per-region flag would repeat one answer on every region but the last. `null` means
 * the side has no lines at all (an unstaged new file's index side, a staged
 * deletion's worktree side), where the question has no answer.
 *
 * Display-only: `assemble` keeps unedited regions byte-for-byte, so nothing here has
 * to come back on the write.
 */
export interface ThreeWayEndingsDto {
  base: boolean | null;
  staged: boolean | null;
  local: boolean | null;
}

/**
 * The full partition. Ascending, gapless and lossless by engine invariant
 * (`ThreeWayAlignment::assert_partition`), so the panes may be rendered straight from
 * `regions` without re-joining anything.
 */
export interface ThreeWayAlignmentDto {
  regions: ThreeWayRegionDto[];
  endings: ThreeWayEndingsDto;
  /**
   * Regions still needing a look, i.e. every non-`stable` region. Shipped so the
   * banner does not re-derive "needs a decision" from a kind enum the engine owns.
   */
  actionable: number;
}

/**
 * Read answer. `path` echoes the request so a tab that re-targets while a read is in
 * flight can drop an answer that is no longer about the file it now shows.
 *
 * `alignment` and `unavailable` are two fields rather than one tagged union because
 * the view renders the same three panes either way and only swaps the banner.
 */
export interface ThreeWayReadDto {
  path: string;
  alignment: ThreeWayAlignmentDto | null;
  unavailable: ThreeWayUnavailableDto | null;
  /**
   * `true` when the alignment was deliberately **not** computed: a pairwise diff
   * outgrew the Myers guards, and a plausible-looking wrong alignment would silently
   * corrupt what the user stages. The fallback is the ordinary two-pane view, which
   * the coarse diff path can still serve. Distinct from an alignment with zero
   * changed regions ("nothing differs"), which is `alignment` present and this false.
   */
  tooLargeToAlign: boolean;
}

/**
 * One region's decision, sent positionally: entry *i* decides the region whose
 * {@link ThreeWayRegionDto.index} is *i*, and a short vector leaves every remaining
 * region staged.
 *
 * `edit.text` is line text **without** terminators, same shape as the read side; the
 * engine re-attaches them from the region's own newline style, which is what keeps a
 * one-line edit in a CRLF file from converting the region.
 *
 * `keep_staged` and `take_local` are side references resolved against the bytes read
 * **at write time**, not content captured at read time: the read is only a preview and
 * the engine has no index-blob-id accessor to build a staleness token from, so
 * `take_local` means "stage what the worktree holds now". A vector that no longer
 * matches the partition is refused (`staging.threeway.stale`) rather than guessed at.
 */
export type ThreeWayChoiceDto =
  | { type: 'keep_staged' }
  | { type: 'take_local' }
  | { type: 'edit'; text: string[] };

/**
 * Write answer: the index either changed or the sentence says why it did not.
 * `changed: false` with `regionsApplied: 0` is the honest "nothing to stage" — a
 * fact, not an error and not a silently-empty success.
 */
export interface ThreeWayStageResultDto {
  snapshot: Snapshot;
  regionsApplied: number;
  changed: boolean;
}

export interface ConsoleResultDto {
  code: number;
  command: string;
  stdout: string;
  stderr: string;
  /** Wall-clock milliseconds git took (DESIGN.md 4.12.8 「耗时」), measured by the engine's
   *  spawn funnel — the same clock that feeds `JobTraceLineDto.durationMs`, so the console
   *  and the job trace cannot disagree about the same child process. */
  durationMs: number;
}

/**
 * Where one config repair was written. The two values differ in blast radius —
 * one repository's `.git/config` versus the user's own `~/.gitconfig` — which is
 * exactly why a confirmation line has to carry it rather than say "setting saved".
 */
export type ConfigScope = 'repository' | 'global_append';

/**
 * A config repair the engine performed, reported from what git now holds rather
 * than from the request. `value` for `safe.directory` is the path the engine
 * normalised, so the dialog can name what entered the user's global config;
 * `alreadyEffective` separates "this changed something" from "it was already set",
 * which is what keeps a retry after a second failure from claiming a write.
 */
export interface ConfigRepairResult {
  setting: string;
  value: string;
  scope: ConfigScope;
  /** Resolved for the post-write confirmation line (recovery.applied.*). */
  messageKey: string;
  alreadyEffective: boolean;
}

/**
 * The verdict of one read-only integrity scan. `messageKey` is pre-resolved
 * because the four sentences are not a boolean; `damaged` stays separate so a
 * caller can style the row without reading copy, and is deliberately false for an
 * answer the engine could not classify — an unrecognised output is not an all-clear.
 */
export interface FsckResult {
  code: number;
  messageKey: string;
  damaged: boolean;
  /** A reachable object is missing outright: history is incomplete, not slow. */
  missingReachable: boolean;
  /** Engine-clipped; for a 「显示详细信息」 disclosure, never the headline. */
  report: string;
  /** A promisor remote exists, so absent objects are expected rather than damage. */
  partialClone: boolean;
}

export interface PushResultDto {
  push: PushStatus;
  pushHint?: PushHintDto;
  pushError?: ApiError;
}

export interface StashDto {
  selector: string;
  index: number;
  /**
   * Full id of the stash commit — the only durable identity of an entry. Use it
   * as `id` for every stash command; the `selector` is a reflog position that
   * renumbers whenever the list changes.
   */
  oid: string;
  /**
   * When the work was stashed, unix seconds. The panel's 时间 column (2.14.1)
   * reads this; it is the stash commit's committer clock, which is the same
   * clock `refs/stash` writes to its reflog.
   */
  time: number;
  message: string;
  branch?: string;
}

export interface StashListDto {
  entries: StashDto[];
}

/**
 * One file inside a stash entry (2.14.1 双击看 diff). `untracked` marks the
 * paths that come from the entry's third parent rather than the tracked diff:
 * content-wise they are additions, but they cannot be shown through the
 * base-vs-stash blob pair, so the viewer routes them separately.
 */
export interface StashFileDto {
  path: string;
  kind: ChangeKind;
  untracked: boolean;
}

/**
 * File list of one stash entry (2.14.1 双击看 diff). Carries no entry identity:
 * the caller already holds the oid it asked for, and each path is rendered
 * through `stashDiff` rather than through the commit route.
 */
export interface StashShowDto {
  files: StashFileDto[];
}

/**
 * Outcome of a stash apply/pop (2.14.1 冲突路由). A conflicted apply is a
 * qualified success — the work landed with markers, HEAD never moved and the
 * entry stayed in the list — so the shell reads `conflicts`/`kept` instead of
 * guessing from the changed list.
 */
/**
 * Outcome of a stash apply/pop (2.14.1 冲突路由), mirroring
 * `core::api::StashApplyOutcomeDto` branch for branch.
 *
 * `blocked` is a value and not an error: the engine declined *before* spawning
 * because something occupies paths the entry's untracked half needs, and git's own
 * refusal only arrives after it has already written the tracked half (probes
 * `.tmp/stashprobe-1212` 4–11). The shell has to be able to say "nothing happened,
 * here is what is in the way" without parsing a failure — the posture of
 * {@link CheckoutOutcomeDto} beside it.
 */
export type StashApplyOutcomeDto =
  | {
      type: 'applied';
      snapshot: Snapshot;
      /**
       * Paths this apply turned conflicted; absent means a clean apply (the engine
       * omits an empty list).
       */
      conflicts?: string[];
      /** Whether the entry is still in the stash list after the request. */
      kept: boolean;
    }
  | {
      type: 'blocked';
      /**
       * Occupied paths, capped by the engine (domain::checkout::MAX_BLOCKED_PATHS)
       * while `pathCount` stays the true total — the same honesty pair as
       * {@link CheckoutBlockedDto}, so a short list is never read as a complete one.
       */
      paths: string[];
      pathCount: number;
      truncated: boolean;
      /**
       * The on-disk files a 「改名」 exit would move, deduplicated and capped the same
       * way `paths` is. A different, shorter list: one file at `sub` refuses both
       * `sub/a.txt` and `sub/b.txt`, so the confirmation has to name these rather
       * than the entry paths above (DESIGN.md D123).
       */
      blockers: StashBlockersDto;
      /** The entry's `stash@{N}` label at request time; positions renumber. */
      selector: string;
    };

/**
 * The blocker half of a {@link StashApplyOutcomeDto} `blocked` refusal: what counts
 * the files standing in the way, as opposed to `paths`, which counts the files the
 * user stashed. A dialog that says "N files will be renamed" reads this one.
 *
 * `movablePaths` and `stuckPaths` partition `paths`: the first is exactly the rename
 * the 「改名」 exit would perform now, the second is the blockers whose every candidate
 * sibling name is taken. The confirmation quotes the first and warns about the second,
 * which is why neither side is derived from `pathCount` in the UI — on a truncated
 * refusal the unlisted blockers were never probed for a name at all.
 */
export interface StashBlockersDto {
  paths: string[];
  pathCount: number;
  truncated: boolean;
  movablePaths: string[];
  stuckPaths: string[];
}

/**
 * One file the 「改名」 exit moved aside, under the name it now has. Both halves are
 * sent because a moved-aside file reads as ordinary untracked work afterwards — the
 * new name is the evidence that nothing was deleted, not an implementation detail.
 */
export interface StashRenamedDto {
  from: string;
  to: string;
}

/**
 * Result of 「改名 + 重试」: the rename and the retry are one command because they are
 * one decision. The retry's answer is carried whole, so a second refusal arrives with
 * its own fresh list — the same arm the plain apply produces, which is what lets one
 * dialog render both.
 */
export interface StashRenameApplyDto {
  /** What actually moved, in rename order; empty when the tree had cleared itself. */
  renamed: StashRenamedDto[];
  outcome: StashApplyOutcomeDto;
}

/** Request shape for a Remotes write operation (2.11.1 `addRemote`). */
export interface RemoteDto {
  name: string;
  url: string;
}

/**
 * One row of the Remotes list. `url` is the credential-masked form the engine
 * stores less any userinfo (DESIGN.md 4.10), so it is a display value and must
 * never be round-tripped back into `setRemoteUrl`; `credentialsEmbedded` is
 * what lets the dialog explain the difference.
 */
export interface RemoteEntryDto {
  name: string;
  /**
   * The configured URL with any embedded userinfo stripped by the engine
   * (`urlmask::mask_remote_url`), so this is safe to display and to hand to a
   * clone — but it is NOT the byte-exact config value whenever
   * {@link credentialsEmbedded} says a credential was baked into the remote, and
   * `setRemoteUrl` must never be fed this masked form. `clone_from_origin`
   * prefills from it because a credential-free URL is exactly what a fresh clone
   * should use; the credential, if there was one, is re-supplied by the
   * credential lane, not smuggled through a clone URL.
   */
  url: string;
  credentialsEmbedded: boolean;
}

export interface RemoteListDto {
  remotes: RemoteEntryDto[];
}

/**
 * The two halves of one credential, as typed by the user (2.10.4 login dialog).
 *
 * Grouped rather than two flat command fields because a half credential can only fail:
 * git's credential protocol needs both lines to answer, so the request type cannot
 * express a username without a password.
 */
export interface CredentialInputDto {
  username: string;
  password: string;
}

/**
 * One remote's credential situation. Never a stored secret — git's credential protocol
 * has no enumerate operation, so a listing of passwords is not a thing this app could
 * build even if it should be.
 */
export interface RemoteCredentialDto {
  name: string;
  /** Credential-masked: a password typed into a remote URL must not leak here. */
  url: string;
  /** `protocol://host`, or absent when the remote is not http(s). */
  target?: string | null;
  /** `true` a helper answers for it, `false` none does, absent = unknown/not probeable. */
  stored?: boolean | null;
  /** The engine holds this credential in memory for the current session. */
  session: boolean;
  credentialsEmbedded: boolean;
}

export interface CredentialTargetsDto {
  remotes: RemoteCredentialDto[];
  /** Host names the in-memory store holds, even for a remote that no longer exists. */
  sessionTargets: string[];
  /** `settings.credential_mode` as applied: `true` = session only, never persisted. */
  sessionMode: boolean;
  /**
   * `false` means the "keep this credential" checkbox must be disabled with an
   * explanation: `git credential approve` exits 0 while storing nothing when the helper
   * list is empty, so offering it would produce a false "saved" every time.
   */
  helperAvailable: boolean;
}

/**
 * Result of an explicit credential save or removal.
 *
 * `messageKey` is resolved in Rust, not phrased from a status enum here: the difference
 * between "a helper saved it", "git accepted it and nothing saved it" and "we could not
 * check" is the whole value of the operation, and a translation file must not be able to
 * collapse those three into one string.
 */
export interface CredentialActionDto {
  messageKey: string;
  /** The `protocol://host` actually touched, after `insteadOf` rewrites. */
  target: string;
  stored: boolean;
}

export type MergeOutcomeKind = 'fast_forward' | 'merged' | 'conflicts';

export interface MergeOutcomeDto {
  kind: MergeOutcomeKind;
  head?: string;
  commit?: string;
  conflicts: number;
}

/**
 * Which write primitive a Drop Selected Changes request resolved to. The toast needs it
 * because the user's words ("remove these files from this commit") describe both outcomes:
 * a selection that covers every file the commit touched *removes the commit*, which is a
 * different fact than "the commit is now smaller".
 */
export type DropRoute = 'head_amend' | 'rebase_amend' | 'whole_commit';

export interface DropChangesDto {
  route: DropRoute;
  /** Expanded path set the reverse patch covered, rename partners included. */
  paths: string[];
  /** Commits re-created with new ids (their tips and local tags moved). */
  replayed: number;
  /** The replay stopped on a conflict; the conflict banner owns what happens next. */
  conflictPending: boolean;
}

/**
 * Which arm the rebase sequencer is in. `running` deliberately covers "no rebase" and
 * "rebase replaying" together: a `break` stop and a failed `exec` write no marker file
 * that a replay does not also write (measured), so nothing on disk distinguishes them
 * and the banner must not narrate either as a stop.
 */
export type RebasePauseKind = 'running' | 'applying' | 'stopped';

/**
 * The rebase's pause state, shipped because `rebase: true` cannot answer the two
 * questions the banner actually asks: is this a stop or a replay, and does leaving it
 * cost the user work? `editing` is the flag a destructive-action guard keys on — at an
 * `edit` stop `git rebase --skip` destroys the staged edit and still exits 0 with a
 * success message (measured, see `RebasePause` in `core/src/domain/rebase.rs`).
 *
 * `labelKey` is the engine's own sentence for the state (precedent:
 * `UndoEligibilityDto.labelKey`); the copy lives in `ui/src/i18n/engineMessages.ts`.
 * `null` means "render no notice", which is a real answer, not a missing key.
 */
export interface RebasePauseDto {
  kind: RebasePauseKind;
  editing: boolean;
  /** Full oid, never abbreviated: it appears in a confirmation the user may act on. */
  commit?: string | null;
  /** Entries already replayed, 1-based. Absent whenever the pair is unreliable. */
  done?: number | null;
  /** Entries the sequencer was given. Arrives with `done` or not at all. */
  total?: number | null;
  labelKey?: string | null;
}

export interface GitOpStateDto {
  merge: boolean;
  rebase: boolean;
  cherryPick: boolean;
  revert: boolean;
  conflicts: boolean;
  blocked: boolean;
  /** Present only for a rebase: which kind of pause, and what it costs to leave it. */
  rebasePause: RebasePauseDto;
}

export interface ConflictContentDto {
  path: string;
  base?: string;
  ours?: string;
  theirs?: string;
  merged?: string;
  binary: boolean;
}

export type RebaseAction = 'pick' | 'reword' | 'edit' | 'squash' | 'fixup' | 'drop';

export interface RebaseEntryDto {
  action: RebaseAction;
  id: string;
  summary: string;
}

export interface RebaseTodoDto {
  entries: RebaseEntryDto[];
}

export interface RebaseStateDto {
  inProgress: boolean;
  conflicts: boolean;
}

export interface BlameLineDto {
  line: number;
  id: string;
  authorName: string;
  authorEmail: string;
  time: number;
  summary: string;
  /** True when the engine stopped walking here by design; "no older version" is unproven. */
  boundary: boolean;
  /** Prior revision and the path it had THERE (old path after renames); null = no traceback. */
  previous: BlamePreviousDto | null;
  /** Parent of `id` when the engine reports it; git 2.56 never does in porcelain. */
  parent: string | null;
}

export interface BlamePreviousDto {
  id: string;
  path: string;
}

export interface BlameDto {
  lines: BlameLineDto[];
}

export interface ReflogEntryDto {
  selector: string;
  id: string;
  action: string;
  summary: string;
  time: number;
}

export interface ReflogDto {
  entries: ReflogEntryDto[];
  hasMore: boolean;
}

export interface CommitListDto {
  commits: CommitDto[];
  hasMore: boolean;
}

export type JobStatus = 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled';

export interface JobDto {
  id: number;
  repoId: string | null;
  kind: string;
  titleKey: string;
  status: JobStatus;
  progress: number | null;
  messageKey: string | null;
  startedAtMs: number;
  finishedAtMs: number | null;
  cancellable: boolean;
}

/** One child process the engine spawned for a job (4.12.8 「Git 控制台记录所有 shell
 *  调用」). `args` and `commandLine` are the same argv in two shapes — the array because
 *  4.12.8 asks for a parameter array and a pane renders one chip per argument, the string
 *  because 复制命令 must paste exactly what the engine ran, quoting included. Both are
 *  already credential-masked engine-side: nothing here may ever show a token. */
export interface JobTraceLineDto {
  program: string;
  args: string[];
  commandLine: string;
  /** `null` = killed by Stop or no status available. Renders as 「已被停止」, never as a
   *  blank slot and never as exit 0. */
  exitCode: number | null;
  durationMs: number;
  output: string;
  /** `output` was cut by the engine's per-line cap; the marker sentence is already inside it. */
  truncated: boolean;
}

/** The Git Console's answer for one job (D90). The "why is this list short" channels are
 *  separate fields because they need different sentences, and the panel must not infer one
 *  from the absence of another:
 *  - `unknownJob` — the id left job retention: 「这条已经不记了」
 *  - `traceAvailable: false` — tracked, but nothing was recorded or it was evicted:
 *    「这条作业没有留下命令记录」. Must never render as "ran no commands".
 *  - `linesRetentionCapped` — the job recorded more than the engine's per-job record cap
 *    keeps: 「共 N 条命令，这里显示最新 M 条」. A property of the job, so Refresh cannot help.
 *  - `linesTruncated` — the newest tail itself did not fit one IPC message: same sentence
 *    shape, but this one is a property of this answer, so the panel keeps offering Refresh. */
export interface JobTraceDto {
  jobId: number;
  unknownJob: boolean;
  traceAvailable: boolean;
  /** Oldest first; a newest-last contiguous suffix when either cap cut the list. */
  lines: JobTraceLineDto[];
  /** Every spawn the job recorded, including what both caps dropped — never derived from
   *  `lines`. The row numbering reads from this, so a quoted "第 3 条" means command 3. */
  commandsTotal: number;
  linesTruncated: boolean;
  linesRetentionCapped: boolean;
  /** Per-job retention ceiling, so a pane can state the limit instead of implying the
   *  transcript is complete. */
  capacityBytes: number;
}

export interface PatchDto {
  text: string;
}

export interface PatchRequestDto {
  patch: string;
  cached: boolean;
  threeWay: boolean;
}

/** What would happen to one file if the patch were applied (2.14.3 「预览」).
 *  `already_applied` is a whole-patch verdict: git only answers "is this change
 *  already in the target?" per patch, so on a mixed patch every file gets it.
 *  `rejected` is the opposite: the engine refuses the patch because this path
 *  leaves the repository, so the row names the line the user has to fix. */
export type PatchFileStatusDto =
  | 'applies'
  | 'already_applied'
  | 'conflict'
  | 'rejected'
  | 'unknown';

/** Change kind a patch section performs; deliberately missing `untracked` and
 *  `conflict`, which patch text cannot express (mirrors `PatchChangeKindDto`). */
export type PatchChangeKindDto = 'added' | 'modified' | 'deleted' | 'renamed';

/** Whole-patch verdict; each member drives different copy and a different Apply
 *  state, which is why "would apply" and "needs 3-way" are not one boolean. */
export type PatchVerdictDto =
  | 'clean'
  | 'conflict'
  | 'rejected'
  | 'needs_three_way'
  | 'empty';

export interface PatchFilePreviewDto {
  path: string;
  oldPath?: string | null;
  kind: PatchChangeKindDto;
  status: PatchFileStatusDto;
  /** Absent means git printed `-`: a binary file. Render it as a binary notice,
   *  never as `0`, which would read as "this file does not change". */
  additions?: number | null;
  deletions?: number | null;
}

/** Read-only preview of an apply (2.14.3). `cached`/`threeWay` come back from
 *  the request so the dialog can refuse a verdict that describes a different
 *  operation than the one it is about to send. */
export interface PatchPreviewDto {
  verdict: PatchVerdictDto;
  files: PatchFilePreviewDto[];
  cached: boolean;
  threeWay: boolean;
  summary: string[];
}

export type IdentityScope = 'repository' | 'global';

/** Config layer an identity value comes from. The names are git's own
 *  `config --list --show-scope` labels, so the settings page, the engine and a
 *  `git config` transcript use one vocabulary (mirrors `IdentitySourceDto`).
 *  `command` is a value injected by `-c key=value` / `GIT_CONFIG_PARAMETERS` for
 *  one invocation, i.e. not something any config file holds.
 *  `null`/absent means the layer could not be attributed — the value is still
 *  real, only the "configured where?" hint is withheld rather than guessed. */
export type IdentitySource = 'local' | 'global' | 'system' | 'worktree' | 'command';

export interface IdentityFieldDto {
  /** Already trimmed: a blank configured value arrives as the field being
   *  absent, because git and the write lane both refuse a blank identity. */
  value: string;
  source?: IdentitySource;
}

/** Which commit field `filterNeedle` is compared against, mirroring the engine's
 *  rule (`domain::logwalk`: email when the needle contains `@`, name otherwise).
 *  Shipped instead of re-derived so the shell's "dim my rows" highlight and the
 *  engine's row filter can never disagree. */
export type AuthorFieldDto = 'name' | 'email';

/** One identity reading. `complete` is the state in which committing needs no
 *  wizard; `filterNeedle` is the value to put in `LogFilterDto.user` for
 *  "my commits" (email when one is usable, name otherwise) and is computed by the
 *  engine because choosing between name and email *is* the matching policy. */
export interface IdentityHalfDto {
  name: IdentityFieldDto | null;
  email: IdentityFieldDto | null;
  complete: boolean;
  filterNeedle?: string;
  filterField?: AuthorFieldDto;
}

/** Answer to `identity` (2.10.3 / 2.11.1 / 5.5): the identity this repository
 *  commits with (`effective`, all layers in git's precedence — the only one that
 *  can be checked against the rows on screen) and the identity the person
 *  configured on this machine (`user`, system + global only, so a cloned
 *  repository's `user.name` is never presented as the user's own). */
export interface IdentityDto {
  effective: IdentityHalfDto;
  user: IdentityHalfDto;
}

/** Why a configured commit template could not be prefilled. `too_large` carries both
 *  the size it found and the budget the engine enforced, so the tooltip quotes real
 *  numbers instead of "too big" and can never quote a budget the engine dropped
 *  (`core/src/domain/config.rs::MAX_TEMPLATE_BYTES` stays the only definition). */
export type CommitTemplateProblem =
  | { type: 'unreadable' }
  | { type: 'too_large'; bytes: number; maxBytes: number }
  | { type: 'not_text' };

/** Answer to `commitTemplate` (DESIGN.md 2.2 ✎ 提交模板): what `commit.template`
 *  would prefill into the commit box. Four states because they need four different
 *  sentences, and three of them are not errors — see the Rust doc on
 *  `CommitTemplateDto`. `path`/`scope` ride on every answered arm so the panel can
 *  say whose setting this is, the same reason identity ships its layer.
 *  `text` is never truncated: an over-budget template arrives as
 *  `broken`/`too_large`, because a silently shortened prefill becomes content in an
 *  immutable commit object. */
export type CommitTemplate =
  | { type: 'not_configured' }
  | { type: 'ready'; text: string; path: string; scope?: IdentitySource }
  | { type: 'broken'; path: string; scope?: IdentitySource; problem: CommitTemplateProblem }
  | { type: 'not_trusted'; path: string; scope?: IdentitySource };

/** Which external-tool setting a detected program belongs to (2.14.4). */
export type ToolKindDto = 'editor' | 'diff' | 'merge' | 'terminal';

/** One installed tool the auto-detection found (2.14.4). `template` is what the
 *  settings page writes when the row is picked: quoted program plus vendor
 *  argument suffix, i.e. the same editable form the user would type. */
export interface ToolCandidateDto {
  name: string;
  kind: ToolKindDto;
  program: string;
  template: string;
}

/** Result of the settings-page test action (2.14.4). `command` is the full line
 *  the template produces; `programFound` distinguishes a bad template from a
 *  program that is no longer installed. */
export interface ToolCheckDto {
  command: string;
  programFound: boolean;
}
/** Result of an external-tool request (2.14.4): the full command line, shown
 *  before anything runs and returned again by the launch itself. */
export interface ToolLaunchDto {
  command: string;
}

/**
 * One diff/merge request from the UI (2.14.4). Hand-written mirror of the
 * generated `export type DiffScenarioDto` in `api/bindings.ts` (source:
 * `src-tauri/src/scenarios.rs`): internally tagged on `kind` with camelCase
 * variants, exactly as the serde attributes declare. Live here rather than
 * imported from bindings.ts because every other command wire type is imported
 * from this mirror (see commands.ts), so the lane has one home for wire types.
 */
export type DiffScenarioDto =
  | { kind: 'worktreeVsHead'; path: string }
  | { kind: 'commitVsParent'; commit: string; path: string }
  | { kind: 'twoCommits'; left: string; right: string; path: string }
  | { kind: 'stashVsBase'; stash: string; path: string }
  | { kind: 'conflictSides'; path: string };

export interface OkDto {
  ok: boolean;
}

export interface CloneRequest {
  url: string;
  destination: string;
  depth?: number;
  /**
   * Credential for this one clone, scoped to the clone's own host and never stored.
   * A clone cannot recover from an auth failure any other way: there is no repository
   * yet, so there is no session to hold a credential and no remote to attach one to.
   */
  credential?: CredentialInputDto;
  /**
   * Also clone the recorded submodules (`--recurse-submodules`). Absent means "no": the
   * field is `#[serde(default)]` because recursion is the option that adds network work and
   * failure surface, so a caller that omits it degrades to the safer behaviour.
   *
   * There is deliberately no separate "shallow the children" flag: the engine only sends
   * `--shallow-submodules` when a `depth` is present, so the children get exactly the depth
   * the user typed and never a depth they did not.
   */
  submodules?: boolean;
}

/**
 * One submodule a recursive clone could not fetch. Hand-written mirror of the generated
 * `export type FailedSubmoduleDto` (source: `core/src/api/advanced.rs`).
 *
 * The display string is chosen in Rust, not here: git names a nested child by a segment
 * relative to its container (`deep` for `child/deep`, probe60 `A1`), so the order the two
 * fields are preferred in is an engine decision. Nothing here is a repository path — the
 * engine derives the label by a string strip on a path git re-spelled, so even a proven label
 * is only addressable when `actionable` says so.
 */
export interface FailedSubmoduleDto {
  /** What to show. Absent only when git named no path at all. */
  label?: string | null;
  /** Whether `label` addresses a folder in this repository, i.e. may seed a per-path repair. */
  actionable: boolean;
  /** git's own words, for the job log. Not for display. */
  path?: string | null;
  /** The source git tried, when git named one. */
  url?: string | null;
}

/**
 * Where the missing submodules can be fetched from, decided by the engine
 * (`core/src/domain/clone.rs` `CloneOutcome::repair_route`).
 *
 * Deliberately one word rather than the panel's path list: the tempting UI version — test the label
 * for a `/` — is wrong for `vendor/a`, a **direct** submodule that is a panel row and is repairable
 * by path even though the separator suggests nesting (probe61 `F2`/`C`/`R`: manifest entry `a` at
 * path `vendor/a`, listed by `submodule status`, refilled by
 * `submodule update --init --force -- vendor/a`). Membership is a property of the destination's
 * index, so the engine reads it and the UI only picks a sentence.
 */
export type CloneRepairRouteDto = 'panel' | 'nested' | 'mixed';

/**
 * What a clone delivered, next to the repository it opened. Hand-written mirror of the
 * generated `export type CloneResultDto` (source: `core/src/api/advanced.rs`).
 *
 * A recursive clone whose child is unreachable still leaves a complete, openable parent, so
 * the open result travels with the shortfall rather than being replaced by it. `summaryKey`
 * is chosen in Rust for the same reason as `FetchResultDto.summaryKey`: a translation must not
 * be able to turn "some of it is missing" into an unqualified success.
 */
export interface CloneResultDto {
  open: OpenRepositoryResultDto;
  /** `clone.done` | `clone.partial`. */
  summaryKey: string;
  failedSubmodules: FailedSubmoduleDto[];
  /**
   * The 「接下来怎么办」 line to show, or absent when no such line may be claimed — a child git
   * could not place inside the destination, or an unreadable index so panel membership is
   * unknown. Silence is a designed outcome (see `cloneOps.cloneReportLines`): the notice still
   * names the folders and their sources, and the Submodules panel remains available because it
   * reads the tree rather than git's stderr.
   */
  repairRoute?: CloneRepairRouteDto | null;
}

export type ResetMode = 'soft' | 'mixed' | 'hard' | 'keep';

export interface TrustReportDto {
  executableKeys: string[];
  hooksPresent: boolean;
  unsafeOwnership: boolean;
  restricted: boolean;
  trusted: boolean;
  /**
   * The audit could not be read, so `restricted` reports a missing check rather than a
   * finding. Every consumer must branch on this before naming a cause: `executableKeys`
   * is empty here because the check never ran, and 「可执行配置：—」 reads as a verdict
   * about the user's repository when the truth is about this window.
   */
  auditUnavailable: boolean;
}

/** Which side a mechanical decision takes (engine judgement vocabulary). */
export type ConflictSideDto = 'ours' | 'theirs';

/** File-level marker-style evidence; drives the zero-decision explanation. */
export type ConflictStyleDto = 'merge' | 'with_base';

/** One block's resolution, both directions on the wire (UI sends, engine answers). */
export type ConflictResolutionDto = 'left' | 'right' | 'both' | 'unresolved';

/** Batch-pass reach, 2.10.3 「可仅左/右」. */
export type ConflictScopeDto = 'both' | 'ours_only' | 'theirs_only';

/** The engine's per-block proof — structural, never an i18n key. */
export type ConflictClassDto =
  | { type: 'non_conflicting'; take: ConflictSideDto }
  | { type: 'simple_both_sides' }
  | { type: 'conflicting' }
  | { type: 'indeterminate_without_base' };

/**
 * Where a block sits in the text it was parsed from, as `[start, end)` line
 * indices. Per block rather than a parallel vector, so a row and its highlight
 * cannot describe different blocks.
 */
export interface ConflictRegionDto {
  block: number;
  start: number;
  end: number;
}

/**
 * One requested change to one block of the text being edited. `block`
 * addresses the parse of the `text` sent alongside it, never a baseline the
 * caller keeps.
 */
export interface ConflictEditDto {
  block: number;
  resolution: ConflictResolutionDto;
}

export interface ConflictBlockDto {
  ours: string[];
  base: string[];
  theirs: string[];
  class: ConflictClassDto;
  /**
   * The one-click action the engine authorises for this block, or null when a
   * human has to choose. The value is sent back verbatim as the edit, so the
   * gate stays on the engine; per-block Accept Left/Right is offered on every
   * block regardless (DESIGN 2.9.2).
   */
  simple: ConflictResolutionDto | null;
  /** Free text after `<<<<<<<`; re-emitted verbatim on local re-render. */
  oursLabel: string;
  /** Free text after `|||||||`; only non-empty when the block has an ancestor section. */
  baseLabel: string;
  /** Free text after `>>>>>>>`. */
  theirsLabel: string;
  region: ConflictRegionDto;
}

export interface ConflictDetailDto {
  path: string;
  blocks: ConflictBlockDto[];
  merged?: string | null;
  binary: boolean;
  style?: ConflictStyleDto;
  /**
   * Blocks the engine parsed — the counter's denominator, fixed at load. The
   * numerator is `conflictCount - openBlocks.length` from each later outcome,
   * because a resolved block has no markers and is therefore no longer a block.
   */
  conflictCount: number;
  parseError?: string;
}

/**
 * Result of an edit pass: the rewritten text plus everything needed to repaint
 * from it, so the editor holds no derived state that could disagree with the
 * bytes on screen. Nothing is written — the dialog owns the text until save.
 */
export interface ConflictEditOutcomeDto {
  text: string;
  /** Open blocks of `text`, renumbered from zero with offsets into that text. */
  blocks: ConflictBlockDto[];
  openCount: number;
  /** Requested indices the parse of the request text did not contain, in request order. */
  unknownBlocks: number[];
  /**
   * Engine message key when the *result* no longer reads (an adopted section
   * containing marker-shaped lines). The surface must refuse to save with that
   * reason; when set, `blocks` is empty and `openCount` zero.
   */
  damaged?: string;
}

/** One audited decision of the scoped batch pass (2.10.3). */
export interface ConflictAutoDecisionDto {
  block: number;
  class: ConflictClassDto;
  resolution: ConflictResolutionDto;
}

export interface ConflictAutoApplyDto {
  outcome: ConflictEditOutcomeDto;
  decisions: ConflictAutoDecisionDto[];
  /** Blocks the pass decided, for the confirmation copy ("3 of 5 resolved"). */
  appliedCount: number;
}

/* ---------------------------------------------------------------- 登记项 ⑥ */
/**
 * The batch scan 「Resolve All Simple Conflicts」 (`core/src/api/conflictscan.rs`).
 *
 * The product position this shape exists to enforce: the entry **lists** candidates,
 * each one previewable, and **applies none of them**. That is why the answer carries
 * a sealed marker instead of a boolean, why every skipped block arrives with its own
 * reason, and why an unreadable file is a row rather than an omission — a batch
 * button must never be able to say "there was nothing to do" when the truth is "I
 * could not read this".
 */

/** The sealed posture: one inhabitant on purpose. See the Rust `NotApplied` doc. */
export type ConflictNotAppliedDto = 'sealed';

/** Why a skipped block is not a candidate of this entry (`domain::SkipReason`). */
export type ConflictSkipReasonDto =
  | { type: 'conflicting' }
  | { type: 'without_base' }
  /** No `|||||||` ancestor section — which side changed is unknowable. */
  | { type: 'decided_by_batch_lane'; take: ConflictSideDto }
  /** The one-click oracle refused it; unreachable today, mirrored so a new
   *  domain arm breaks this switch loudly instead of rendering `undefined`. */
  | { type: 'oracle_refusal' };

/** Who has to act on a skipped row — the engine's own projection of `needs()`. */
export type ConflictSkipAudienceDto = 'human' | 'batch_button' | 'refused';

/**
 * What accepting one candidate would do to one block.
 *
 * `resolved` is **display data**: it is clipped to the engine's preview budget, so
 * nothing may count its length. The untruncated length is `resolvedLines`, and
 * `previewTruncated` self-reports the clip — the panel says "showing X of N" from
 * those two rather than from the array it is holding.
 */
export interface BlockPreviewDto {
  resolved: string[];
  /** Lines the block occupies today, marker lines included; never clipped. */
  beforeLines: number;
  afterLines: number;
  /** The untruncated adopted length, from the same read as `resolved`. */
  resolvedLines: number;
  previewTruncated: boolean;
  /** Engine key when the adopted text no longer re-reads as a conflict file. */
  damaged?: string;
}

/** A block this entry could take; acceptance stays the per-block edit/save flow. */
export interface ConflictScanCandidateDto {
  region: ConflictRegionDto;
  class: ConflictClassDto;
  resolution: ConflictResolutionDto;
  preview: BlockPreviewDto;
}

/** A block this entry deliberately leaves to another surface. */
export interface ConflictScanSkippedDto {
  region: ConflictRegionDto;
  class: ConflictClassDto;
  reason: ConflictSkipReasonDto;
  audience: ConflictSkipAudienceDto;
}

/**
 * Which lane refused to read a conflicted file. Every arm already has an engine
 * `message_key` behind it — this union only names the lane, so the panel can say in
 * git's words why a file has no rows.
 */
export type ConflictScanRefusalDto =
  | { type: 'not_text' }
  | { type: 'not_utf8' }
  | { type: 'lone_cr' }
  /** Past the byte-edit gate; `size` is the measured byte length. */
  | { type: 'too_large'; size: number }
  | { type: 'not_file' }
  /** Listed as conflicted by the index but absent from the worktree. */
  | { type: 'missing' }
  | { type: 'damaged'; messageKey: string }
  | { type: 'read_failed'; code: string; messageKey: string };

/**
 * One conflicted file. `reason` stays nested rather than flattened: the refusal is
 * itself tagged with `type`, and two `type` tags in one map would let the inner one
 * win — the panel reads `type === 'unreadable'` first, then `reason.type`.
 */
export type ConflictScanFileDto =
  | {
      type: 'scanned';
      path: string;
      style: ConflictStyleDto;
      candidates: ConflictScanCandidateDto[];
      skipped: ConflictScanSkippedDto[];
    }
  | { type: 'unreadable'; path: string; reason: ConflictScanRefusalDto };

/** Header numbers, projected from the engine's tally — never recomputed from `files`. */
export interface ConflictScanTotalsDto {
  filesScanned: number;
  filesUnreadable: number;
  filesWithCandidates: number;
  candidateBlocks: number;
  skippedBlocks: number;
}

export interface ConflictScanDto {
  notApplied: ConflictNotAppliedDto;
  files: ConflictScanFileDto[];
  totals: ConflictScanTotalsDto;
  /** Conflicted files in the repo, including any the scan cut off. */
  conflictedFilesTotal: number;
  /** True when `files` covers only the first `SCAN_FILES_MAX` conflicted files. */
  filesTruncated: boolean;
}

export interface RefSnapshotDto {
  head?: string | null;
  headRef?: string | null;
  branches: Record<string, string>;
}

export interface UndoRecordDto {
  id: string;
  kind: string;
  repoId: string;
  timestampMs: number;
  before: RefSnapshotDto;
  after: RefSnapshotDto;
  summary?: string | null;
}

export type UndoEligibility = 'allowed' | 'stale_refs' | 'no_change' | 'not_undoable';

export interface UndoStateDto {
  record?: UndoRecordDto | null;
  eligibility: UndoEligibility;
}

export interface UndoHistoryDto {
  records: UndoRecordDto[];
  hasMore: boolean;
}

// ---------------------------------------------------------------------------
// Worktrees — mirrors the worktree DTOs in `core/src/api/advanced.rs`
// (DESIGN.md 2.9.2 "Worktree").
// ---------------------------------------------------------------------------

/**
 * One row of the worktree panel.
 *
 * Has no `dirty` field even though the 2.9.2 mock sketches one in the same row: dirt is
 * a status scan of *that* working copy, so a field on the row would tax every
 * Add/Remove/Prune reply — they embed the whole list — with N scans the user never asked
 * for, and would break the list's "exactly one `worktree list --porcelain`" contract.
 * The badge arrives beside the list through {@link WorktreeDirtiesDto}, joined by `path`.
 */
export interface WorktreeDto {
  /** Absolute path as git printed it (forward slashes on Windows). */
  path: string;
  /** Full commit id, or absent for a bare repository. */
  head?: string | null;
  /**
   * Branch name without `refs/heads/`, or absent when detached, bare or mid-operation.
   * Never a raw sha: git reuses its `branch` line during a rebase to carry a commit.
   */
  branch?: string | null;
  /** HEAD is not on a branch, so commits made here belong to none. */
  detached: boolean;
  /** Bare repository: no working copy, so nothing can be staged or opened here. */
  bare: boolean;
  locked: boolean;
  /** Repository-authored free text: render as data, never as markup (DESIGN.md 4.10). */
  lockReason?: string | null;
  /** git considers the registration stale; `worktreePrune` is the only fix. */
  prunable: boolean;
  /** The main working copy — Remove is disabled on this row because git refuses it. */
  main: boolean;
  /** This row is the directory the current tab is showing. */
  current: boolean;
}

export interface WorktreeListDto {
  worktrees: WorktreeDto[];
  /**
   * Count rather than something the panel derives from the rows, so a future filter
   * cannot silently change what the Prune button thinks it will do.
   */
  prunable: number;
  /** Linked worktrees, i.e. excluding the main copy; not `len - 1` (a bare repository has no main row). */
  linked: number;
}

/**
 * What the new working copy should check out — the three things 2.9.2 "Add" offers.
 *
 * Each variant carries its own payload instead of sharing one `revision` slot with a mode
 * discriminator. The shared slot is what made a new branch from a non-HEAD start point
 * impossible (one string could not mean both "branch to create" and "start from"), and it
 * let the dialog's default silently become a different operation. With the payload inside
 * the variant, `-b` without a name and `--detach` together are unwritable, and the dialog
 * error can name the exact box (`name` / `revision` / `startPoint`).
 *
 * An empty box is still expressible, so the engine refuses a blank `name` or `checkout`
 * revision (`worktree.branch_name_required` / `worktree.origin_required`). A blank
 * `detached` revision is *not* an error: it is the request "detach at HEAD".
 */
export type WorktreeAddTarget =
  /** Create `name`, cut from `startPoint` (any revision, e.g. `feat`, `v1.2`, `HEAD~2`) or from HEAD. */
  | { type: 'new_branch'; name: string; startPoint?: string | null }
  /** Check out an existing revision in the new working copy. */
  | { type: 'checkout'; revision: string }
  /** Detached HEAD at `revision`, or at HEAD when it is absent. */
  | { type: 'detached'; revision?: string | null };

export interface WorktreeAddRequestDto {
  /** May be relative to the repository root; validated in the engine before anything spawns. */
  path: string;
  /**
   * Kept flat beside `path` rather than duplicated into every target variant: every variant
   * needs both, and a caller that had to switch on the target to read the destination would
   * do it in three places that can disagree.
   */
  target: WorktreeAddTarget;
  /**
   * `null`/absent follows the global `git.runHooks` setting; `false` skips this
   * repository's `post-checkout` for this one creation. Not a sandbox — a checkout also
   * applies smudge filters, which is what the trust gate covers.
   */
  runHooks?: boolean | null;
}

export interface WorktreeMutationDto {
  worktrees: WorktreeListDto;
  /**
   * Paths actually affected. For prune this can be fewer than the dry run promised
   * (a lock, or a race with another window), so the message must quote this list.
   */
  affected: string[];
}

/**
 * What the dirty column may say about one row — mirrors `WorktreeDirtyStateDto` in
 * `core/src/api/advanced.rs`.
 *
 * Six states rather than a boolean because "clean" is a claim with consequences: it is
 * what makes the Remove control on the same row safe to press. So a row that was never
 * scanned, could not be scanned, or has no working copy at all must say so instead of
 * falling into the optimistic arm. `not_scanned` renders no badge plus a disclosed count.
 */
export type WorktreeDirtyState =
  | 'clean'
  | 'dirty'
  | 'unknown'
  | 'no_working_copy'
  | 'unavailable'
  | 'not_scanned';

/** One row of the dirty answer. `path` is the join key onto {@link WorktreeDto.path}. */
export interface WorktreeDirtyDto {
  path: string;
  state: WorktreeDirtyState;
}

/**
 * The answer to `worktreeDirties`: the whole dirty column in one reply.
 *
 * **One entry per listed row**, including the rows that will never carry a badge
 * (`no_working_copy`, `unavailable`, `not_scanned`). The panel therefore never infers a
 * state from its own row flags — the engine's rule "a row with no working copy must not
 * look clean" stays in one place, and a row missing from this list is a bug rather than a
 * state. `unscanned` must be disclosed when non-zero: the scan is capped by cost, and a
 * silently missing badge reads as "clean".
 */
export interface WorktreeDirtiesDto {
  /** One entry per row, in git's listing order, so badges fill top-down. */
  dirties: WorktreeDirtyDto[];
  /** Readable rows the cost cap dropped. Must be shown, not swallowed. */
  unscanned: number;
}

/**
 * Submodule lifecycle state (DESIGN.md 2.9.2, 采纳 3) — mirrors
 * `SubmoduleStateDto` in `core/src/api/advanced.rs`.
 *
 * The five states are the shapes the engine derives from manifest × status ×
 * gitlink presence, and they are what the row's action set keys off. The action
 * itself travels on the row as `action` rather than being re-derived from this
 * tag here, so the Rust state table stays the single authority on what a button
 * may do.
 */
export type SubmoduleStateDto =
  /** `.gitmodules` names it and the index records a gitlink, but nothing is checked out. */
  | 'missing'
  /** A gitlink exists with no `[submodule "<name>"]` section — `sync`-shaped breakage. */
  | 'unconfigured'
  /** Cloned metadata, no content: `git submodule init`/`update` is the fix. */
  | 'uninitialized'
  /** The gitlink itself is mid-conflict; no checkout can be trusted. */
  | 'merge_conflicted'
  /** Populated, and the child worktree answers for its HEAD. */
  | 'populated';

/**
 * The label a row's single action button carries — mirrors `SubmoduleActionDto`.
 *
 * An enum rather than the `canUpdate` / `canInit` pair this lane used to carry,
 * because both labels sit on **one** command (the engine always passes
 * `--init`): two independent booleans for one call invite a UI to render "if
 * either", or to pick the label that matches only some states. A `populated` row
 * whose checkout trails the recording and an `uninitialized` row need the same
 * command with different words — and "no action" is a third answer neither
 * boolean could express without lying. `null` is that third answer.
 */
export type SubmoduleActionDto =
  /** Registered, no checkout: this click clones, so it may reach the network. */
  | 'init'
  /** An existing checkout moves onto the commit the superproject records. */
  | 'update';

/**
 * The ↑/↓ badge class — mirrors `DeviationClassDto`. `unknown` is a rendered
 * state ("not counted yet / not countable"), not an absence: the row says
 * `deviation: undefined` for the absence and this class for what to draw, so a
 * skipped probe can never be misread as "in sync" (DESIGN.md D32).
 */
export type DeviationClassDto = 'ahead' | 'behind' | 'diverged' | 'matching' | 'unknown';

/** Raw ↑/↓ counts, so a row can say "2 ahead, 1 behind" instead of only "diverged". */
export interface CommitDeviationDto {
  ahead: number;
  behind: number;
}

/**
 * Whether a row's manifest URL and its local registration can be compared, and
 * whether they agree — mirrors `SubmoduleUrlSyncDto`.
 *
 * Four states where a UI would happily accept a boolean. Two of them mean
 * **draw nothing**, and that is the whole point:
 * - `unknown` — nothing to compare (no manifest URL, no registration, or a lane
 *   that never read config). An older payload lands here rather than claiming
 *   `matching`.
 * - `relative` — the manifest URL is relative, so what git registers is its
 *   *resolution*, not its text. Measured (`.tmp/probe47.log` D2): `url = ../child`
 *   plus a sync returns rc 0 with `Synchronizing submodule url for 'sub'` while
 *   the registration holds an absolute path, so a textual check would call a
 *   healthy repository out-of-date forever.
 *
 * `out_of_sync` is the only state that may say "out of date", and the only one
 * where offering Sync is worth the user's attention.
 */
export type SubmoduleUrlSyncDto = 'unknown' | 'relative' | 'matching' | 'out_of_sync';

/**
 * One submodule row, plus the two facts the write lane needs to explain itself.
 *
 * The action button is labelled from `action` and the Sync affordance from
 * `urlSync`; neither is derived in TypeScript from `state`, because the state
 * table that decides them is Rust's and a second copy here would be a second
 * opinion that can disagree with the engine on a click that clones.
 */
export interface SubmoduleRowDto {
  /** Repo-relative path with forward slashes, so the panel can reveal it without joining. */
  path: string;
  /**
   * The `[submodule "<name>"]` section name — `git submodule sync`'s addressing
   * unit, and not always derivable from `path`. Absent exactly when `state` is
   * `unconfigured`: no manifest, no name.
   */
  name?: string | null;
  /** Manifest URL with any userinfo masked. */
  url?: string | null;
  /** The *unmasked* URL carried userinfo (DESIGN.md 4.10 warning posture). */
  credentialsEmbedded: boolean;
  /** Configured branch from the manifest, for the detail line. */
  branch?: string | null;
  state: SubmoduleStateDto;
  /**
   * `'+'`: checked out at a commit other than the gitlink the *index* records.
   * Deliberately separate from `deviation`, which compares against the recorded
   * commit after the manifest join — the two disagree daily in real repositories.
   */
  headDiffersFromIndex: boolean;
  /** The child worktree holds unrecorded work. */
  dirty: boolean;
  /**
   * Absent until the adapter's probe pass counted this row — and absent forever
   * for states with no checkout, or rows past the probe cap
   * (`deviationTruncated`).
   */
  deviation?: CommitDeviationDto | null;
  deviationClass: DeviationClassDto;
  /** `git describe` suffix from the status line, credential-scrubbed. */
  describe?: string | null;
  /**
   * The row's write affordance: which verb labels the action button, or absent
   * when no submodule command is safe for this state. One command sits behind
   * both labels (the engine always passes `--init`), so this is a label, not a
   * second command choice.
   */
  action?: SubmoduleActionDto | null;
  /**
   * The URL the *child* is actually registered with, masked like `url`, absent
   * when there is no child to ask or the probe pass did not reach this row.
   *
   * This is what makes Sync explainable rather than superstitious: after a
   * `.gitmodules` URL edit, an update alone leaves the child on the old remote,
   * and the user's next fetch inside it dies with `fatal: '<old url>' does not
   * appear to be a git repository` — a message that never mentions the manifest
   * two directories up (`.tmp/probe40.log` P1a). With both URLs on the row the
   * panel can name that before the fetch does. Absent rather than empty when
   * unknown, so "not measured" can never render as "differs".
   */
  registeredUrl?: string | null;
  /**
   * Whether the two URLs agree — or whether they can be compared at all.
   *
   * Computed engine-side because both URLs arrive masked and two *different*
   * tokens can mask to the same display text; the only meaningful comparison is
   * the one made on the pre-masking strings. See `SubmoduleUrlSyncDto` for why
   * two of the four states must draw nothing.
   */
  urlSync: SubmoduleUrlSyncDto;
}

/**
 * `repo_dispatch { type: 'submodules' }` answer.
 *
 * No row cap on the list: the input is the index's gitlink set plus the
 * manifest, so there is no `node_modules`-shaped flood to cap. The *deviation*
 * pass is spawn-bound (two child-repo spawns per populated row), so honesty
 * travels as `deviationTruncated`: when true, at least one populated row carries
 * no deviation because it was never counted, and those rows must render as
 * unknown, not as in-sync.
 */
export interface SubmoduleListDto {
  submodules: SubmoduleRowDto[];
  deviationTruncated: boolean;
}

/**
 * `repo_dispatch { type: 'submoduleUpdate' }` body — mirrors
 * `SubmoduleUpdateRequestDto`. Init and Update share this one request because
 * they share one command; the label came from the row's `action`, so intent has
 * one source rather than a flag that can contradict it.
 *
 * `paths` is required and non-empty, and the emptiness check is a product
 * decision, not validation theatre: with no pathspec git applies the command to
 * *every* submodule, so a UI bug that sent `[]` would silently clone and check
 * out children the user never selected. "Update all" is sent as the explicit
 * full list the listing produced, which also lets the confirmation dialog name
 * every repository it is about to touch.
 */
export interface SubmoduleUpdateRequestDto {
  /**
   * Selected submodule paths, repo-relative with forward slashes — exactly the
   * strings the rows carry, so the panel cannot address a path the listing never
   * produced. The engine frames each as a literal pathspec, which is also what
   * stops a name beginning with `-` from becoming an option.
   */
  paths: string[];
  /**
   * Discard the child's uncommitted work and force the recorded checkout.
   *
   * Deliberately without a default anywhere in the pipeline: a forced update
   * replaced a tracked edit at rc 0 (`.tmp/probe36.log` F_force_dirty) and the
   * same for a file that was **untracked** (`.tmp/probe37.log` U2) — content with
   * no git object anywhere, unrecoverable. So the UI must show which files are at
   * stake before offering it. `false` is what git's own refusal does anyway.
   */
  force: boolean;
  /**
   * Whether the child's `post-checkout` hook may run. Absent follows the global
   * `git.runHooks` setting (resolved by the router, the only layer holding
   * settings); `false` skips the hook for this one call. Not theatre — the child's
   * hook measurably fires during `submodule update --init --checkout`, and the
   * argv-level override suppresses it while the checkout still succeeds.
   */
  runHooks?: boolean | null;
  /**
   * Allow the `file://` transport for this one call.
   *
   * A per-request, user-confirmed opt-in the engine never applies on its own: git
   * blocks local-path submodule clones by default (CVE-2022-39253), and a
   * repository-local `protocol.file.allow=always` is itself on the trust module's
   * list of keys that make a repository report as dangerous. Without it a
   * local-filesystem child is simply unusable, so the copy that sets this has to
   * say it widens what this click may read.
   */
  localTransport?: boolean;
}

/**
 * `repo_dispatch { type: 'submoduleSync' }` body — mirrors
 * `SubmoduleSyncRequestDto`.
 *
 * Non-empty for the same reason as the update request's `paths`, and it is the
 * only field: sync neither moves a checkout nor runs a hook, so it has no
 * `force`, no `runHooks` and no transport concern. Keeping the commands as
 * separate requests rather than one request with ignored fields is what stops a
 * "Sync" click from appearing to have options that do nothing.
 */
export interface SubmoduleSyncRequestDto {
  paths: string[];
}

/**
 * The refreshed listing after a submodule write, plus the rows it touched —
 * mirrors `SubmoduleMutationDto`.
 *
 * The panel never renders a state the engine invented, and a submodule write in
 * particular can leave the rows in a combination no caller could predict (one
 * stale child URL blocks every child in the call — `.tmp/probe36.log`
 * R_partial_clone), so the answer is whatever git reports now, not an optimistic
 * patch of the previous list. `affected` comes from the caller's own selection
 * rather than from git's output, because output is not a reliable signal here: a
 * sync prints one line per *registered* child whether or not its URL changed, and
 * an update that had nothing to do prints nothing at all. Use it to highlight
 * rows, never to claim success — success is the states in `submodules`.
 */
export interface SubmoduleMutationDto {
  submodules: SubmoduleListDto;
  affected: string[];
}

// ---------------------------------------------------------------------------
// Git LFS — mirrors `core/src/api/lfs.rs` (structs and four enums camelCase,
// the state-vocabulary enums snake_case). Every one of the 26 shapes reaches
// TypeScript through one of the seven `lfs*` `RepoCommand` variants, which is
// why `scripts/check-bindings.mjs` feeds `lfs.rs` to its parser: the mirror is
// gated, not folklore. Copy rule for the whole section: wherever the engine
// ships a `messageKey`/`message_key` beside a state (gate, plan, entry, run),
// the panel renders THAT key; only the per-row vocabulary the engine sends as
// bare tags (`WorktreeKindDto`/`ObjectLocationDto`) gets panel-side label
// tables — and that asymmetry is also why none of these names is aliased into
// `ALIASES`: the alias criterion is "the plain non-Dto name is the label a UI
// table keys off", and no plain LFS name plays that role.
// Float-ish counts are plain `number` per the file-wide rule: the generator's
// `number | null` on f64 fields is noise the gate does not ask for.
// ---------------------------------------------------------------------------

/**
 * A parsed `git-lfs/x.y.z` answer — mirrors `LfsVersionDto`. Exists because
 * "installed" and "usable" are different claims: the version floor decision is
 * the engine's (`domain::MIN_LFS_VERSION`), but the settings page still has to
 * show WHICH version it rejected, and forwarding raw stdout for the UI to
 * re-parse would split one decision across two languages. u32 halves, so the
 * numbers are exact in TS without comment.
 */
export interface LfsVersionDto {
  major: number;
  minor: number;
  patch: number;
}

/**
 * Which half of the availability question the answer is — mirrors
 * `LfsAvailabilityStateDto`. A tagged union rather than a status code because
 * each tag has different advice: a missing binary is fixed by installing, a
 * too-old one by upgrading, an unrecognised banner by checking the install —
 * and `unrecognised` must never be silently folded into "present".
 */
export type LfsAvailabilityStateDto =
/** The binary answered with a parseable version. */
| { type: 'present'; version: LfsVersionDto }
/** `git: 'lfs' is not a git command.` — the install-prompt case. */
| { type: 'binaryMissing' }
/** Installed but below the engine floor; copy says upgrade, not install. */
| { type: 'versionTooOld'; version: LfsVersionDto }
/**
 * The binary answered but the version line was not `git-lfs/x.y.z…`. `raw` is
 * the clipped first line for the diagnostics dialog only — never interpolated
 * into a sentence (DESIGN 4.12.2).
 */
| { type: 'unrecognised'; raw: string };

/**
 * Availability plus its copy key in one object — mirrors `LfsAvailabilityDto`.
 * Exists so a panel renders availability from one fetch without re-deriving
 * prose from a tag: `messageKey` ships from the domain, so a key rename cannot
 * drift half-way between engine and UI (the `GitProbeDto.errorKey` precedent).
 */
export interface LfsAvailabilityDto {
  state: LfsAvailabilityStateDto;
  /** `lfs.available` / `lfs.binary_missing` / `lfs.version_too_old` … */
  messageKey: string;
}

/**
 * Why transfers are blocked, if they are — mirrors `LfsBlockCauseDto`. One tag
 * per distinct fix, so the panel never tells a user to install when the
 * install is already there and merely unreadable (`versionUnreadable`) or the
 * repository could not be read at all (`stateUnknown` — a probe failure is not
 * "your repository is misconfigured").
 */
export type LfsBlockCauseDto =
/** git-lfs is not installed. */
| 'binaryMissing'
/** Installed below the engine floor. */
| 'versionTooOld'
/** Version line unreadable; the floor is unverifiable — check the install. */
| 'versionUnreadable'
/** This repository has not been set up for LFS. */
| 'notInitialised'
/** Repository-side state could not be read — retry, don't re-configure. */
| 'stateUnknown';

/**
 * Repo-level LFS setup state — mirrors `LfsInitialisedDto`. Three-way rather
 * than a bool for the reason the domain gives: a failed read must not be
 * reported as "this repository is not set up for Git LFS" — `unknown` is what
 * keeps that lie unrenderable.
 */
export type LfsInitialisedDto = 'yes' | 'no' | 'unknown';

/**
 * The LFS gate as the UI sees it — mirrors `LfsGateDto` (DESIGN.md 2.10.4). The
 * single most important thing about this type is what the panel must NOT do
 * with it: re-derive `blocked` from `availability`/`initialised`. The engine
 * owns the severity order; the panel renders `blocked` plus its key, and the
 * two-seam design (gate always renderable, transfers offered only when the
 * gate allows) is why `blocked` is optional while the rest is mandatory.
 */
export interface LfsGateDto {
  availability: LfsAvailabilityDto;
  /** Repo-level `filter.lfs.process` present. `no` alone is not a fault. */
  initialised: LfsInitialisedDto;
  /** Copy key for `initialised` itself, so the state is statable unblocked. */
  initialisedMessageKey: string;
  /** `Some` ⇒ every transfer is refused and the view is pointer-only. */
  blocked?: LfsBlockCauseDto | null;
  /** Copy key for `blocked` when set (e.g. `lfs.not_initialised`). */
  blockedMessageKey?: string | null;
}

/**
 * What one path physically is in the working tree — mirrors `WorktreeKindDto`.
 * The row kind behind "the file list is not the file's content": a pointer
 * file and materialised content are different states with different actions,
 * and `malformed_pointer` is why transfers can be refused per-row. Declared in
 * `lfs.rs` and shared with checkout DTOs, hence the no-Dto alias is
 * inappropriate — this IS the wire name.
 */
export type WorktreeKindDto =
/** Real file content on disk. */
| 'materialised'
/** A pointer file where content should be. */
| 'pointer_file'
/** Something pointer-shaped but unparseable. */
| 'malformed_pointer'
/** Not on disk at all. */
| 'absent'
/** Git says the path is not LFS-tracked. */
| 'not_lfs_tracked';

/**
 * Where an LFS object lives locally — mirrors `ObjectLocationDto`. Separate
 * from worktree kind because a materialised file can still lack its cache
 * object (push would then fail) and a pointer can have its object cached (pull
 * would then be a no-op) — one boolean could not express either combination,
 * and `unknown` (unverifiable cache walk) must not read as `notCached`.
 */
export type ObjectLocationDto =
/** In `.git/lfs/objects`. */
| 'cached'
/** Verified not in the cache. */
| 'not_cached'
/** The cache walk could not answer. */
| 'unknown';

/**
 * Why git treats one path as an LFS path — mirrors `FilterAttributionDto`, the
 * repository's own attribute resolution (`git check-attr filter`). Carried
 * separately from `trackedByLfs` because they answer different questions: this
 * one is "what do the rules say", where `unset` (a rule removed it) and
 * `unspecified` (no rule covers it) are different fixes; the verdict is "do the
 * rules and the bytes/listing agree". `unknown` is the absence of an answer and
 * must never render as "not an LFS file".
 */
export type FilterAttributionDto =
/** A rule names the git-lfs filter for this path. */
| 'lfs'
/** A rule sets `filter`, but to something that is not the git-lfs driver. */
| 'not_lfs'
/** A rule explicitly removed `filter` (`-filter`). */
| 'unset'
/** No attribute rule covers the path. */
| 'unspecified'
/** Attribution could not be resolved — unanswered, unclassifiable, or failed. */
| 'unknown';

/**
 * One row of the status list — mirrors `LfsPathStatusDto`. Exists because the
 * panel's central honesty claim ("this repo has no LFS files" only when the
 * engine proved it) needs per-path kinds, and paths ride as forward-slash
 * repo-relative strings like every other list in this file.
 */
export interface LfsPathStatusDto {
  path: string;
  kind: WorktreeKindDto;
  object: ObjectLocationDto;
  attribution: FilterAttributionDto;
  /**
   * The engine's join of the attribute rule with the bytes/listing evidence.
   * Three states, and `null`/absent is not "false": it means the two sources
   * refuse to agree (or the check-attr pass could not ask), which is the one
   * case the panel must say "unknown" instead of naming a cause.
   */
  trackedByLfs?: boolean | null;
  /** Absent for `not_lfs_tracked` / malformed pointers — nothing to name. */
  oid?: string | null;
  /** Declared size from the pointer, not the object — `formatBytes` display. */
  size?: number | null;
}

/**
 * The status lane's answer — mirrors `LfsStatusDto`. The gate travels INSIDE
 * the status so the empty-list case can never misread: an empty `paths` beside
 * a blocked gate means "could not look / pointer-only degrade", not "no LFS
 * files". `truncated` is the engine's own admission that the list stops at its
 * cap — the panel owes an 「等 N 个」 tail and must not re-count or slice.
 */
export interface LfsStatusDto {
  gate: LfsGateDto;
  paths: LfsPathStatusDto[];
  truncated: boolean;
}

/**
 * The exact git-lfs spawn one of the three plan commands decided on — mirrors
 * `LfsPlanDto`, and the inbound payload of `lfsRun`. The full verb/scope matrix
 * is spelled as tags because the panel must run back WHAT IT SHOWED in the
 * confirm dialog: a plan that could be re-interpreted at run time (say,
 * `pushAll` silently narrowed) would make the confirmation a lie.
 */
export type LfsPlanDto =
/** `git lfs fetch --all`. */
| { type: 'fetchAll' }
/** Fetch only these paths. */
| { type: 'fetchPaths'; paths: string[] }
/** `git lfs pull --all` — downloads AND overwrites working-tree files. */
| { type: 'pullAll' }
/** Pull only these paths. */
| { type: 'pullPaths'; paths: string[] }
/** `git lfs push --all <remote>`. */
| { type: 'pushAll'; remote: string }
/** Push exactly these objects (the missing-cache repair path). */
| { type: 'pushObjectIds'; remote: string; oids: string[] };

/**
 * Why a plan decision looks like this — mirrors `LfsPlanReasonDto`. Seven tags
 * because seven different sentences, and the difference matters to the user:
 * `nothingToDo` is good news, `emptyScope` is the panel's own bug-shaped input,
 * `unaddressableScope` names a path the deny list cannot carry (the engine
 * hands over the offender rather than a rule to re-implement).
 */
export type LfsPlanReasonDto =
/** The plan may run. */
| { type: 'ready' }
/** The gate refuses; the cause nests rather than flattens — one severity truth. */
| { type: 'blocked'; cause: LfsBlockCauseDto }
/** Everything asked for is already where it should be. */
| { type: 'nothingToDo' }
/** Nothing was selected and `all` was not set. */
| { type: 'emptyScope' }
/** Selection contained no LFS-tracked path. */
| { type: 'noEligiblePaths' }
/** The include list cannot address this path; copy names it via {{context}}. */
| { type: 'unaddressableScope'; path: string }
/** Push oids could not be resolved locally. */
| { type: 'unresolvedPushOids' };

/**
 * What one path would do in a plan — mirrors `EntryActionDto`. The confirm
 * dialog needs per-row verbs because a plan is routinely mixed (some rows
 * transfer, some skip, one is blocked); a single summary count would hide the
 * blocked row inside "4 files to transfer".
 */
export type EntryActionDto =
/** Bytes must move. */
| 'needs_transfer'
/** Would transfer but already has it — stays listed, honest no-op. */
| 'transfer_not_needed'
/** Content present; a pull would skip. */
| 'content_present_skip'
/** Not an LFS path. */
| 'not_lfs_tracked'
/** Pointer unparseable; transfer refused for this row. */
| 'blocked_malformed_pointer'
/** Push refused: object not in local cache. */
| 'push_blocked_missing_cache';

/**
 * One entry of a plan listing — mirrors `LfsPlanEntryDto`. Mirrors the status
 * row's shape on purpose (same path/kind/object triple) so the panel renders
 * the confirm table and the status table from one row vocabulary, plus the
 * action verb and the engine's copy key for it.
 */
export interface LfsPlanEntryDto {
  path: string;
  kind: WorktreeKindDto;
  object: ObjectLocationDto;
  oid?: string | null;
  size?: number | null;
  action: EntryActionDto;
  messageKey: string;
}

/**
 * The answer of all three plan commands — mirrors `LfsPlanDecisionDto`. This
 * is the consent shape: `allowed` + `plan` is what `lfsRun` echoes back,
 * `reason`/`reasonMessageKey` is what a refusal says INSTEAD of the plan, and
 * `bytesAtStake` is the number the confirm dialog quotes before a pull
 * overwrites files. `degradedToPointerOnly` is the DESIGN.md 2.10.4 degrade flag
 * (transfers off, pointer view intact) and `truncated` the same honesty tail
 * as the status list — the plan still covers everything, the listing stops.
 */
export interface LfsPlanDecisionDto {
  allowed: boolean;
  /** Present exactly when `allowed`; run with it or not at all. */
  plan?: LfsPlanDto | null;
  reason: LfsPlanReasonDto;
  reasonMessageKey: string;
  degradedToPointerOnly: boolean;
  truncated: boolean;
  entries: LfsPlanEntryDto[];
  /** Declared bytes of the objects that would move (f64-range proved in Rust). */
  bytesAtStake: number;
}

/**
 * The verb a captured run corresponds to — mirrors `LfsVerbDto`. Echoed in job
 * telemetry so the job log names the same word the plan used; UI-side it is
 * only needed to type job payloads, which is the whole reason it is mirrored.
 */
export type LfsVerbDto = 'fetch' | 'pull' | 'push' | 'checkout' | 'other';

/**
 * An object the plan named that provably is not where it should be — mirrors
 * `LfsMissingObjectDto`. Path and oid travel together because after a partial
 * push the user needs both: which file is at risk, and what to re-push.
 */
export interface LfsMissingObjectDto {
  path: string;
  oid: string;
}

/**
 * `(done, total)` from a git-lfs progress line — mirrors `LfsProgressHintDto`.
 * Optional-inside-outcome by design ("hint"-qualified): progress output is
 * terminal-formatted and may be absent, so consumers must not require it.
 * Object counts, not bytes — exact in `number` by the Rust-side range proof.
 */
export interface LfsProgressHintDto {
  done: number;
  total: number;
}

/**
 * The classified failure of one git-lfs run — mirrors `LfsFailureDto`. Exists
 * so the failure UI can quote a known cause with known advice instead of
 * inventing an explanation; `unknown` keeps `rc` + a raw excerpt for 「显示详情」
 * (the `ApiError.context` posture), and the two Option payloads carry the
 * identifying noun when git named one (oid / path).
 */
export type LfsFailureDto =
/** The binary disappeared between plan and run. */
| { type: 'binaryMissing' }
/** The hook could not be spawned at all. */
| { type: 'hookSpawnFailed' }
/** Repository was not initialised when the child ran. */
| { type: 'notInitialised' }
/** Version floor failed at run time. */
| { type: 'versionTooOld' }
/** The remote is missing an object (the measured push-rejection case). */
| { type: 'remoteMissingObject'; oid?: string | null }
/** A local object vanished between plan and run. */
| { type: 'missingLocalObject' }
/** Network / transport failure. */
| { type: 'transport' }
/** Checkout-time smudge failed for a path. */
| { type: 'smudgeFailed'; path?: string | null }
/** Unclassified: exit code + clipped raw output for the details dialog. */
| { type: 'unknown'; rc?: number | null; raw: string };

/**
 * The classified result of one git-lfs run — mirrors `LfsRunOutcomeDto`, the
 * load-bearing shape of the lane. Four tags and NO success flag: `partial`
 * means "some bytes moved, these did not" (measured push: 3/4 uploaded then a
 * missing-object rejection), and a boolean would let a renderer show the green
 * tick anyway. `failed` carries the engine's own copy key beside the failure
 * for the same reason as everywhere else in this section.
 */
export type LfsRunOutcomeDto =
/** git-lfs exited cleanly having reported no shortfall. */
| { type: 'complete' }
/** Some objects moved; these provably did not. */
| { type: 'partial'; missing: LfsMissingObjectDto[]; transferredHint?: LfsProgressHintDto | null }
/** The user cancelled the job. */
| { type: 'cancelled' }
/** The run failed; `messageKey` is the sentence, `failure` the evidence. */
| { type: 'failed'; failure: LfsFailureDto; messageKey: string };

/**
 * One hook situation an install would meet — mirrors `HookStateDto`. Mirrored
 * rather than flattened into booleans because the three cases carry different
 * advice: `owned` has nothing to do, `none` will create files, `foreign` is
 * the ONLY case where a plain install refuses and `--force` would overwrite
 * something the user wrote.
 */
export type HookStateDto =
/** The existing hooks already call git-lfs. */
| 'owned'
/** No hooks yet; an install creates them. */
| 'none'
/** Hooks exist that git-lfs does not own — the `--force` case. */
| 'foreign';

/**
 * How much of the `filter.lfs.*` setup the repository has — mirrors
 * `LocalFilterStateDto`. `partial` keeps both key lists rather than a count:
 * the actionable half of a half-configured filter is WHICH key survived.
 */
export type LocalFilterStateDto =
/** No filter config at all. */
| { type: 'absent' }
/** Some keys present, some missing — both lists, not a ratio. */
| { type: 'partial'; present: string[]; missing: string[] }
/** The full filter trio is configured. */
| { type: 'complete' };

/**
 * What an explicit `git lfs install --local` would meet here — mirrors
 * `LfsInstallPreviewDto`. Doubles as the post-install answer. The panel hides
 * the install button when the command answers `null` (nothing to do), so a
 * click can never offer a no-op; and `forceAvailable` is computed from the
 * engine's own hook scan (non-empty `foreignHooks` ⇔ true), which is what lets
 * the destructive checkbox appear only when something of the user's would be
 * replaced — and the named `foreignHooks` are what DESIGN 2.7 demands: a
 * warning the user can verify.
 */
export interface LfsInstallPreviewDto {
  availability: LfsAvailabilityDto;
  filters: LocalFilterStateDto;
  filtersMessageKey: string;
  hookState: HookStateDto;
  hookStateMessageKey: string;
  /** Hooks already calling git-lfs — named so the user sees what is NOT in the way. */
  lfsOwnedHooks: string[];
  /** Hooks git-lfs does not own — the files `--force` would replace. */
  foreignHooks: string[];
  /** Real hook files only (git's `*.sample` templates excluded). */
  totalHooks: number;
  /** Directory an install writes into, as git resolves `core.hooksPath`. */
  hooksDir: string;
  /** `core.hooksPath` points somewhere shared — the write escapes this checkout. */
  hooksPathOverride: boolean;
  /** Whether `--force` may be offered at all; never derive it in the panel. */
  forceAvailable: boolean;
}

/**
 * The scope half of the three plan commands' inbound bodies — mirrors
 * `LfsScopeDto`. All-or-explicit-paths instead of "empty array means all": the
 * accidental empty selection is exactly the case that must NOT silently
 * escalate into a whole-repository transfer. `paths` is optional on the wire
 * only because serde skips the empty vec; treat absent as `[]`.
 */
export interface LfsScopeDto {
  all: boolean;
  paths?: string[];
}

/**
 * Delivery evidence after one LFS run — mirrors `LfsDeliveryDto`, answering
 * what the exit code cannot (a measured `fetch --all` exited 0 having moved
 * zero objects). Three states rather than a bool because the middle case is
 * real: an unreadable cache proves nothing, and `unverifiable` must never be
 * collapsed into `allPresent` — rendering it green is the same lie as rc-0.
 */
export type LfsDeliveryDto =
/** Every planned object is now in the local cache. */
| 'allPresent'
/** Cache readable; at least one planned object provably absent. */
| 'incomplete'
/** Cache unreadable — delivery unverifiable. Never rendered as success. */
| 'unverifiable';

/**
 * A run plus what the engine can prove about it afterwards — mirrors
 * `LfsRunReportDto`. The outcome is what git-lfs said, the delivery is what
 * the object cache now shows, and the three separate counts exist because the
 * displayed plan is capped while the spawn may address more — "all objects
 * arrived" has to be able to show HOW MANY. `dryRun` is what stops the panel
 * painting a preview as a delivery failure. `snapshot`, when present (exactly
 * a non-dry pull that touched the working tree), must be adopted via
 * `appStore.applySnapshot` before any change row is shown — it is "here is
 * what it is now", not a refresh hint.
 */
export interface LfsRunReportDto {
  outcome: LfsRunOutcomeDto;
  delivery: LfsDeliveryDto;
  checked: number;
  present: number;
  missing: number;
  dryRun: boolean;
  /** Present exactly when the engine invalidated its own cache. */
  snapshot?: Snapshot | null;
}

// ---------------------------------------------------------------------------
// Host-key probe — mirrors `core/src/domain/hostkey.rs` (serde `camelCase`,
// snake_case state values). Structurally checked against the generated
// `bindings.ts` mirrors by `scripts/check-bindings.mjs`.
// ---------------------------------------------------------------------------

/** Whether this review is a first meeting or a replaced identity. */
export type HostKeyStateDto =
  /** Nothing is recorded for the pattern — the S3a refusal shape. */
  | 'first_contact'
  /**
   * Keys are already recorded for the pattern. `changed` names the S4 banner
   * case; a probe whose recorded lines all match the offered ones (the
   * already-trusted race) still reports it with an empty `recordedConflicts`.
   */
  | 'changed';

/** One key offered by (or recorded for) the host, with both printed fingerprints. */
export interface OfferedKeyDto {
  /** Wire algorithm name as it appears in known_hosts (`ssh-ed25519`, …). */
  keyType: string;
  bits: number;
  /** `ssh-keygen -l` display form, `SHA256:` prefix included. */
  sha256: string;
  /** `ssh-keygen -E md5 -l` display form, `MD5:` prefix included. */
  md5: string;
  /** The exact line `recordHostKey` writes. */
  knownHostsLine: string;
}

/** The whole probe result the fingerprint dialog is built from. */
export interface HostKeyProbeDto {
  /** known_hosts pattern the engine looked up (`host` or `[host]:port`). */
  pattern: string;
  /** `host` / `host:port` label, never a URL (4.10). */
  target: string;
  /** The remote name the failed operation named, when it named one. */
  remote: string | null;
  /** Host token exactly as the remote URL spells it, alias or not. */
  host: string;
  port: number;
  /** True when the host token may be a `~/.ssh/config` alias we cannot resolve. */
  possiblyAlias: boolean;
  state: HostKeyStateDto;
  /** Keys the server presented, `ssh`-preference order first. */
  offered: OfferedKeyDto[];
  /** Recorded keys for the pattern that the offered set does not contain. */
  recordedConflicts: OfferedKeyDto[];
}

// ---------------------------------------------------------------------------
// Typed command registry — mirrors `RepoCommand` in `core/src/api/mod.rs`
// (internally tagged with `type`, camelCase variant names and fields).
// ---------------------------------------------------------------------------

export type RepoCommand =
  | { type: 'open'; path: string }
  | { type: 'close'; repoId: string }
  | { type: 'activateTab'; repoId: string }
  | { type: 'tabsStatus' }
  | { type: 'refreshStatus'; repoId: string }
  | { type: 'fetchSnapshot'; repoId: string }
  | { type: 'watchStatus'; repoId: string }
  | {
      type: 'log';
      repoId: string;
      frontier?: LogFrontierDto[];
      starts?: string[];
      limit: number;
      filter?: LogFilterDto;
    }
  | { type: 'logDetail'; repoId: string; id: string }
  | { type: 'branchTree'; repoId: string }
  | {
      type: 'diff';
      repoId: string;
      path: string;
      /** Omitted means `head`; see `DiffBaseline` for why the tag is not nullable. */
      base?: DiffBaseline | null;
      strategy?: WhitespaceStrategy | null;
      context?: number | null;
    }
  | { type: 'stage'; repoId: string; paths: string[]; stage: boolean }
  | { type: 'listIgnored'; repoId: string }
  | { type: 'ignore'; repoId: string; paths: string[]; target: IgnoreTarget }
  | { type: 'readIgnore'; repoId: string; address: string }
  | { type: 'saveIgnore'; repoId: string; address: string; body: string; token?: string | null }
  | { type: 'readFile'; repoId: string; path: string }
  | {
      type: 'saveFile';
      repoId: string;
      path: string;
      text: string;
      terminator: EditTerminatorDto;
      finalNewline: EditFinalNewlineDto;
      bom: boolean;
      eol: EolProfileDto;
      token?: string | null;
    }
  | { type: 'deleteUntracked'; repoId: string; paths: string[] }
  | { type: 'reveal'; repoId: string; path: string }
  | { type: 'rollback'; repoId: string; paths: string[]; deleteAdded: boolean }
  /** 「取得此版本」 (2.12): `commit` is a hex oid; `confirm` replays with permission. */
  | { type: 'restoreFromCommit'; repoId: string; commit: string; paths: string[]; confirm: boolean }
  | {
      type: 'commit';
      repoId: string;
      message: string;
      paths: string[];
      amend: boolean;
      amendOptions?: AmendOptionsDto | null;
      options?: CommitOptionsDto;
    }
  | {
      type: 'commitAndPush';
      repoId: string;
      message: string;
      paths: string[];
      amend: boolean;
      amendOptions?: AmendOptionsDto | null;
      options?: CommitOptionsDto;
    }
  | { type: 'recentMessages'; repoId: string; limit: number }
  | { type: 'commitTemplate'; repoId: string }
  | { type: 'checkoutBranch'; repoId: string; name: string }
  | { type: 'checkoutBranchSmart'; repoId: string; name: string }
  | { type: 'checkoutRenameBlockers'; repoId: string; name: string }
  | { type: 'checkoutRenameAndSwitch'; repoId: string; name: string }
  | { type: 'checkoutRevision'; repoId: string; id: string }
  | { type: 'operationState'; repoId: string }
  | { type: 'stashList'; repoId: string }
  | { type: 'remotes'; repoId: string }
  | { type: 'addRemote'; repoId: string; remote: RemoteDto }
  | { type: 'removeRemote'; repoId: string; name: string }
  | { type: 'renameRemote'; repoId: string; old: string; new: string }
  | { type: 'setRemoteUrl'; repoId: string; name: string; url: string }
  | { type: 'credentialTargets'; repoId: string }
  | {
      type: 'credentialSave';
      repoId: string;
      remote: string;
      credential: CredentialInputDto;
      keep: boolean;
    }
  | { type: 'credentialForget'; repoId: string; remote: string }
  | { type: 'worktrees'; repoId: string }
  | { type: 'worktreeDirties'; repoId: string }
  | { type: 'worktreeAdd'; repoId: string; request: WorktreeAddRequestDto }
  | { type: 'worktreeRemove'; repoId: string; path: string; force: boolean }
  | { type: 'worktreePrune'; repoId: string; dryRun: boolean }
  | { type: 'submodules'; repoId: string }
  /**
   * Init / Update for the selected children (2.9.2). One variant for both
   * labels: the engine always sends `--init`, and the button's verb comes from
   * the row's `action`, so the panel cannot offer a command the engine would
   * run differently. Runs as a job — it may clone children of unbounded size.
   */
  | { type: 'submoduleUpdate'; repoId: string; request: SubmoduleUpdateRequestDto }
  /**
   * Copies the manifest URL into this clone's config for the selected children
   * ("Sync"). Separate from update because update cannot repair a moved remote
   * URL, and separate in the wire rather than as a flag because a "Sync" entry
   * point with a `force` and a `runHooks` field that do nothing is a dialog that
   * lies about its own options.
   */
  | { type: 'submoduleSync'; repoId: string; request: SubmoduleSyncRequestDto }
  /**
   * Read the LFS lane: gate + per-path kinds + the engine's own truncation
   * flag. Read-only and deliberately not trust-gated, because the DESIGN
   * pointer-only promise has to hold for a repository the user has not
   * trusted yet — the gate sentence is the whole answer in that state.
   */
  | { type: 'lfsStatus'; repoId: string }
  /**
   * What `git lfs install --local` would meet. `null` means there is nothing
   * to do and the panel HIDES the install action on it — the hiding is the
   * honesty, a disabled button would imply a doable action.
   */
  | { type: 'lfsInstallPreview'; repoId: string }
  /**
   * Run the install. Trust-gated engine-side; `force` replaces hooks git-lfs
   * does not own and may only be offered from a preview whose
   * `forceAvailable` is true.
   */
  | { type: 'lfsInstall'; repoId: string; force: boolean }
  /** Decide a download without materialising content (pointer view stays). */
  | { type: 'lfsPlanFetch'; repoId: string; scope: LfsScopeDto }
  /** Decide a download PLUS the checkout that overwrites working-tree files. */
  | { type: 'lfsPlanPull'; repoId: string; scope: LfsScopeDto }
  /**
   * Decide an upload. `remote` absent resolves the way the Push button does;
   * serde-defaulted, so omitting it is the wire spelling of "engine decides".
   */
  | { type: 'lfsPlanPush'; repoId: string; scope: LfsScopeDto; remote?: string | null }
  /**
   * Execute a plan the user just confirmed — always the exact `plan` from the
   * decision, never a re-derived one. `dryRun` previews without transferring
   * and is what stops the report renderer from painting a preview as a failure.
   */
  | { type: 'lfsRun'; repoId: string; plan: LfsPlanDto; dryRun: boolean }
  | { type: 'fetch'; repoId: string; remote?: string | null }
  | { type: 'fetchAll'; repoId: string }
  | { type: 'fetchUnshallow'; repoId: string; remote?: string | null }
  | { type: 'pull'; repoId: string; options?: PullOptions; remote?: string | null; branch?: string | null }
  /**
   * Read-only answer to the two Update Project questions. Separate from
   * `updateProject` because the dialog opens *before* the user decides: a
   * checkbox whose label is a guess is how a destructive default becomes a
   * surprise. The prune half runs as a dry-run, so nothing is written.
   *
   * Carries no `remote`/`branch`, unlike every sibling here, and that is the
   * point: the preview contacts *every* remote (the cleanup question is
   * per-branch, not per-remote) and pulls nothing.
   */
  | { type: 'updatePreview'; repoId: string }
  | {
      type: 'updateProject';
      repoId: string;
      options?: UpdateOptionsDto;
      remote?: string | null;
      branch?: string | null;
    }
  | { type: 'push'; repoId: string; options: PushOptionsDto }
  | { type: 'createBranch'; repoId: string; name: string; at?: string | null; checkout: boolean }
  | { type: 'renameBranch'; repoId: string; old: string; new: string }
  | { type: 'deleteBranch'; repoId: string; name: string; force: boolean }
  | { type: 'setUpstream'; repoId: string; branch: string; upstream: string }
  | { type: 'createTag'; repoId: string; name: string; at?: string | null; message?: string | null }
  | { type: 'deleteTag'; repoId: string; name: string }
  | { type: 'pushTag'; repoId: string; name: string }
  | { type: 'deleteRemoteBranch'; repoId: string; name: string; remote?: string | null }
  | {
      type: 'stashPush';
      repoId: string;
      message?: string | null;
      includeUntracked: boolean;
      /** Empty means the whole repository (2.14.1 进阶 按路径暂存). */
      paths?: string[];
      keepIndex?: boolean;
    }
  /**
   * Every stash command below addresses an entry by `id`, the entry's oid from
   * `stashList` — never by the `stash@{N}` label the panel shows. A selector is
   * a reflog position, so a list that changed since the panel painted (another
   * window, a CLI `git stash`, a Drop one row up) makes it point at a different
   * entry, and consuming or deleting the wrong entry is unrecoverable.
   */
  | { type: 'stashApply'; repoId: string; id: string; pop: boolean }
  | { type: 'stashDrop'; repoId: string; id: string }
  /**
   * What a 「改名」 exit would move out of the way, re-read on demand and moving
   * nothing. A separate read rather than the `blockers` the refusal already carries
   * because the dialog opens this after the user pressed 「改名」, and a confirmation
   * must quote the count the engine would act on now.
   */
  | { type: 'stashRenameBlockers'; repoId: string; id: string }
  /** Rename the blockers, then retry the refused verb — one decision, one command. */
  | { type: 'stashRenameAndApply'; repoId: string; id: string; pop: boolean }
  | { type: 'stashShow'; repoId: string; id: string }
  | {
      type: 'stashDiff';
      repoId: string;
      id: string;
      path: string;
      /** Must be the flag `stashShow` reported for this path: the untracked half
       *  lives in the entry's third parent and has no baseline. */
      untracked: boolean;
      strategy?: WhitespaceStrategy | null;
      context?: number | null;
    }
  | {
      type: 'stashPatch';
      repoId: string;
      id: string;
      strategy?: WhitespaceStrategy | null;
    }
  | { type: 'stashCreateBranch'; repoId: string; id: string; name: string }
  | {
      /**
       * `ack` is required, the `rebaseSkip` posture below: the engine refuses an
       * unacknowledged **hard** reset that would drop uncommitted tracked work
       * (`reset.hard_drops_work`), so a caller cannot forget the field by omitting it.
       * Only the user's own confirmation sets it true — see `resetOps.ts`.
       */
      type: 'resetTo'
      repoId: string
      id: string
      mode: ResetMode
      ack: boolean
    }
  | { type: 'undoCommit'; repoId: string }
  /**
   * `paths` narrows the revert to the selected files of each id (DESIGN.md
   * 2.11.4). `null`/absent means "the whole commit", and the UI must send
   * neither rather than every file: the two shapes use different write primitives,
   * so an all-files list is not an equivalent spelling of "everything".
   *
   * `mainline` is the 1-based parent a merge is replayed against, sent only for the
   * whole-commit lane. One value per batch is enough because every selected commit
   * validates it against its own parent count, so a non-merge simply refuses it. The
   * dialog offers `1..=` the smallest selected merge's parent count, which is always
   * a legal answer for every row in the batch.
   */
  | {
      type: 'revert'
      repoId: string
      ids: string[]
      noCommit: boolean
      paths?: string[] | null
      mainline?: number | null
    }
  | { type: 'cherryPick'; repoId: string; ids: string[]; noCommit: boolean; mainline?: number | null }
  | { type: 'dropCommit'; repoId: string; id: string }
  /**
   * 2.11.4 `:536` 「Drop Selected Changes」. `paths` is mandatory and non-empty: unlike a
   * revert, "no files selected" has no meaning here, so the whole-commit case is the
   * `dropCommit` command above rather than an empty list on this one.
   */
  | { type: 'dropCommitPaths'; repoId: string; id: string; paths: string[] }
  | { type: 'reword'; repoId: string; id: string; message: string }
  | { type: 'merge'; repoId: string; id: string; noFf: boolean; message?: string | null }
  | { type: 'rebaseState'; repoId: string }
  | { type: 'startRebase'; repoId: string; upstream: string; newBase?: string | null; todo?: RebaseTodoDto | null }
  | { type: 'rebaseContinue'; repoId: string }
  /**
   * 2.10.2 sequencer steps that can end the rebase. `ack` acknowledges that the step
   * discards uncommitted work beyond the commit being dropped; the engine refuses
   * without it, so the surfaces that show the confirmation send `true` and every other
   * caller gets `rebase.skip_drops_unrelated_work`. Required with no serde default, the
   * same shape as `submoduleUpdate`'s `force`.
   */
  | { type: 'rebaseSkip'; repoId: string; ack: boolean }
  | { type: 'rebaseAbort'; repoId: string; ack: boolean }
  | { type: 'markResolved'; repoId: string; paths: string[] }
  /**
   * Resolve conflicts by removing the paths. Separate command rather than a flag on
   * `markResolved` because the two take opposite actions on the same file and only
   * the conflict state decides which is right: `markResolved` keeps the version git
   * left in the worktree, this deletes it. Gate the item on
   * `ChangeDto.removalAllowed`, and warn the user that the file is deleted — the
   * engine refuses anything else, but a refusal is a worse experience than a menu
   * that never offered it.
   */
  | { type: 'resolveByRemoval'; repoId: string; paths: string[] }
  | { type: 'stageHunks'; repoId: string; path: string; hunks: number[]; context?: number | null; strategy?: WhitespaceStrategy | null }
  /**
   * Hunk-level unstage (DESIGN.md 2.9.1 hunk tier, reverse direction): the
   * selected hunks of the HEAD-vs-index diff leave the index, every other staged
   * hunk stays. The mirror of `stageHunks` — same positional hunk keys, opposite
   * projection side (`core/src/domain/hunk_grain.rs`). Indices address the
   * staged diff this tab rendered, so a stale selection is refused by the engine
   * rather than applied to whatever the index looks like now.
   *
   * `context`/`strategy` are the viewer's partition inputs (`settings.diff
   * .contextLines` / `.whitespace`). Positions only mean what the screen showed
   * inside the partition that produced them, and the unstage keeps the *complement*
   * of the selection — so an unstage that recomputed at the design default could
   * remove a hunk the user never pointed at, with an in-range index that cannot be
   * reported as stale. The engine refuses that pairing instead.
   */
  | { type: 'unstageHunks'; repoId: string; path: string; hunks: number[]; context?: number | null; strategy?: WhitespaceStrategy | null }
  /**
   * 「还原此 Hunk」 (DESIGN.md D101): the selected hunks of the HEAD-vs-worktree diff
   * return to HEAD in the worktree, and the index is never touched.
   *
   * `context`/`strategy` are the viewer's partition inputs, exactly as in
   * `stageHunks`/`unstageHunks` — a hunk index only means something against the
   * partition it was drawn from.
   *
   * `viewedToken` is the `worktreeToken` the Diff panel received with the hunks being
   * reverted. It is what makes the staleness check about content instead of about
   * arithmetic: an out-of-date index can be perfectly in range while pointing at
   * different text. Omitting it weakens the engine's verdict to the range check, so
   * the panel passes it whenever it has one.
   *
   * `confirm` answers a previous `needs_confirmation`; the engine re-decides from live
   * state, so a file that moved while the dialog was open can still answer stale.
   */
  | {
      type: 'revertHunks';
      repoId: string;
      path: string;
      hunks: number[];
      context?: number | null;
      strategy?: WhitespaceStrategy | null;
      viewedToken?: string | null;
      confirm?: boolean;
    }
  | { type: 'stageLines'; repoId: string; path: string; lines: StageLineDto[] }
  /**
   * Line-level unstage (DESIGN.md 2.9.1): the selected lines of the HEAD-vs-index
   * diff leave the index, the worktree keeps its content. The mirror of
   * `stageLines` — same selection shape, opposite projection side
   * (`core/src/domain/stage_lines.rs`).
   */
  | { type: 'unstageLines'; repoId: string; path: string; lines: StageLineDto[] }
  /**
   * Staged-scope read (HEAD vs index) — the viewer the unstage selection is made
   * in, so it answers in the same line numbering `unstageLines` consumes.
   */
  | { type: 'stagedDiff'; repoId: string; path: string; strategy?: WhitespaceStrategy | null; context?: number | null }
  /** 3-way staging read (`:513`); refuses rather than rendering a shape it cannot show. */
  | { type: 'threeWayRead'; repoId: string; path: string }
  /**
   * 3-way staging write. `choices` is positional — entry *i* decides region *i* and a
   * short vector leaves the rest staged (see {@link ThreeWayChoiceDto}).
   */
  | { type: 'threeWayStage'; repoId: string; path: string; choices: ThreeWayChoiceDto[] }
  | { type: 'continueOperation'; repoId: string; message?: string | null }
  | { type: 'abortOperation'; repoId: string }
  | { type: 'conflictDetail'; repoId: string; path: string }
  | { type: 'saveResolution'; repoId: string; path: string; content: string }
  | { type: 'editConflicts'; repoId: string; path: string; text: string; edits: ConflictEditDto[] }
  | { type: 'autoApplyConflicts'; repoId: string; path: string; text: string; scope: ConflictScopeDto }
  /**
   * 登记项 ⑥ 「Resolve All Simple Conflicts」: a repository-wide scan that lists the
   * blocks the engine could resolve and applies none. Its own command rather than a
   * flag on `autoApplyConflicts`, because that one edits the text of one already-open
   * file while this one reads every conflicted file — a repo-wide claim must not ride
   * on a per-file write lane. `scopePaths` narrows the scan by intersecting the
   * conflicted set; omit it to scan the whole repository.
   */
  | { type: 'conflictScanBatch'; repoId: string; scopePaths?: string[] | null }
  | { type: 'trustReport'; repoId: string }
  | { type: 'acceptTrust'; repoId: string }
  /**
   * Perform the config repair a failure dialog offered. The `action` is the arm from
   * that failure's own `recovery`, sent back verbatim: the engine re-resolves it
   * against its allowlist, so a renderer cannot ask for a setting by name.
   */
  | { type: 'applyRepair'; repoId: string; action: RecoveryAction }
  /** Read-only integrity scan; a cancellable job, so callers get a job handle. */
  | { type: 'fsck'; repoId: string }
  | { type: 'undoState'; repoId: string }
  | { type: 'undoLast'; repoId: string }
  | { type: 'undoHistory'; repoId: string; limit: number }
  | { type: 'conflictContent'; repoId: string; path: string }
  | { type: 'applyPatch'; repoId: string; request: PatchRequestDto }
  | { type: 'previewPatch'; repoId: string; request: PatchRequestDto }
  | { type: 'blame'; repoId: string; path: string; rev?: string | null }
  | { type: 'fileHistory'; repoId: string; path: string; rev?: string | null; limit: number }
  | {
      type: 'compare';
      repoId: string;
      left: string;
      right: string;
      mode: CompareMode;
      limit: number;
      cursor?: number | null;
    }
  | { type: 'compareLocal'; repoId: string; rev: string }
  | { type: 'reflog'; repoId: string; limit: number }
  | { type: 'worktreePatch'; repoId: string; paths?: string[]; strategy?: WhitespaceStrategy | null }
  | { type: 'stagedPatch'; repoId: string; paths?: string[]; strategy?: WhitespaceStrategy | null }
  | { type: 'commitPatch'; repoId: string; id: string; strategy?: WhitespaceStrategy | null }
  | { type: 'identity'; repoId: string }
  | { type: 'setIdentity'; repoId: string; name: string; email: string; scope: IdentityScope }
  | ({ type: 'clone' } & CloneRequest)
  | { type: 'gitConsole'; repoId: string; args: string[] }
  | { type: 'pushPreview'; repoId: string; branch: string; limit: number }
  | { type: 'init'; path: string }
  | { type: 'assessEol'; repoId: string; paths: string[] }
  | { type: 'assessSpace'; repoId: string; paths: string[] }
  | { type: 'applyEolFix'; repoId: string; paths: string[] }
  | { type: 'jobsList' }
  | { type: 'jobCancel'; id: number }
  /** One job's recorded shell calls, for the Git Console (4.12.8 / D90). Read-only and
   *  answered from memory — a job that aged out answers `unknownJob`, it does not fail. */
  | { type: 'jobTrace'; id: number }
  /** DESIGN.md 4.10 「关闭标签时批量取消」. Fired before `close` so the close does not queue
   *  behind the operation it is meant to end. Answers the jobs it stopped. */
  | { type: 'jobsCancelRepo'; repoId: string }
  /** The same clause's branch-switch half, narrower: only the kinds whose interruption is
   *  idempotent (`fetch`, `fsck`), so a click on a branch never kills a push halfway out. */
  | { type: 'jobsCancelRepoReads'; repoId: string }
  /**
   * What does this remote's ssh server offer *today*, for the host-key
   * decision dialog (DESIGN.md 2.11). `remote` absent is resolved engine-side
   * to the same default remote the fetch/push lanes use — the UI never mints
   * `"origin"`. A cancellable job; emits no snapshot.
   */
  | { type: 'probeHostKey'; repoId: string; remote?: string | null }
  /**
   * Append one fingerprint-confirmed known_hosts line (DESIGN.md 2.11 Accept).
   * The engine re-validates the line before writing.
   */
  | { type: 'recordHostKey'; repoId: string; line: string }
  /**
   * `probeHostKey` for the Clone dialog (DESIGN.md 2.10.4 「SSH host key」, the
   * repo-less door). A clone has no repository, so there is no remote *name* to
   * resolve and no `repoId` to key the job's ledger against — the address the user
   * typed *is* the remote. The engine still runs it through `ls-remote --get-url`
   * so an `insteadOf` rewrite is honored, which is why the probe answers with the
   * rewritten host: the fingerprint must belong to the machine the clone will
   * actually contact. Non-SSH input refuses with `hostkey.not_ssh_url`.
   */
  | { type: 'probeHostKeyUrl'; url: string }
  /**
   * `recordHostKey` for the Clone dialog. One line, nothing else: no repository to
   * scope it to and no trust gate (4.10 gates a repository; the authorisation for
   * this write is the fingerprint dialog that just displayed the line).
   */
  | { type: 'recordHostKeyUrl'; line: string };

/** Result type of each dispatchable command (mirrors router::dispatch). */
export interface RepoCommandResult {
  open: OpenRepositoryResultDto;
  close: null;
  activateTab: TabStateDto;
  tabsStatus: TabsStateDto;
  refreshStatus: Snapshot;
  fetchSnapshot: Snapshot;
  watchStatus: WatchNotice;
  log: LogPageDto;
  logDetail: CommitDetailDto;
  branchTree: BranchTreeDto;
  diff: FileDiffDto;
  stage: Snapshot;
  listIgnored: IgnoredListDto;
  ignore: IgnoreResultDto;
  readIgnore: IgnoreFileDto;
  saveIgnore: IgnoreFileDto;
  readFile: WorktreeFileReadDto;
  saveFile: WorktreeFileSaveDto;
  deleteUntracked: Snapshot;
  reveal: string;
  rollback: RollbackResultDto;
  restoreFromCommit: RestoreOutcomeDto;
  commit: CommitResultDto;
  commitAndPush: CommitAndPushResultDto;
  recentMessages: RecentMessagesDto;
  commitTemplate: CommitTemplate;
  checkoutBranch: Snapshot;
  checkoutBranchSmart: CheckoutOutcomeDto;
  checkoutRenameBlockers: CheckoutRenameBlockersDto;
  checkoutRenameAndSwitch: CheckoutRenameSwitchDto;
  checkoutRevision: Snapshot;
  operationState: GitOpStateDto;
  stashList: StashListDto;
  remotes: RemoteListDto;
  addRemote: OkDto;
  removeRemote: OkDto;
  renameRemote: OkDto;
  setRemoteUrl: OkDto;
  credentialTargets: CredentialTargetsDto;
  credentialSave: CredentialActionDto;
  credentialForget: CredentialActionDto;
  worktrees: WorktreeListDto;
  worktreeDirties: WorktreeDirtiesDto;
  worktreeAdd: WorktreeMutationDto;
  worktreeRemove: WorktreeMutationDto;
  worktreePrune: WorktreeMutationDto;
  submodules: SubmoduleListDto;
  submoduleUpdate: SubmoduleMutationDto;
  submoduleSync: SubmoduleMutationDto;
  /** The status lane: gate, rows, truncation — `LfsStatusDto`. */
  lfsStatus: LfsStatusDto;
  /** `null` ⇒ nothing to install ⇒ the panel hides the install action. */
  lfsInstallPreview: LfsInstallPreviewDto | null;
  /** Post-install the same preview shape, so the panel re-reads via one type. */
  lfsInstall: LfsInstallPreviewDto | null;
  /** Consent payloads: the three plan verbs answer the same decision shape. */
  lfsPlanFetch: LfsPlanDecisionDto;
  lfsPlanPull: LfsPlanDecisionDto;
  lfsPlanPush: LfsPlanDecisionDto;
  /** The run report, counts + delivery evidence + optional fresh snapshot. */
  lfsRun: LfsRunReportDto;
  fetch: FetchResultDto;
  fetchAll: FetchResultDto;
  fetchUnshallow: FetchResultDto;
  pull: PullResultDto;
  updatePreview: UpdatePreviewResultDto;
  updateProject: UpdateResultDto;
  push: PushResultDto;
  createBranch: Snapshot;
  renameBranch: Snapshot;
  deleteBranch: Snapshot;
  setUpstream: Snapshot;
  createTag: Snapshot;
  deleteTag: Snapshot;
  pushTag: OkDto;
  deleteRemoteBranch: Snapshot;
  stashPush: Snapshot;
  stashApply: StashApplyOutcomeDto;
  stashDrop: Snapshot;
  stashRenameBlockers: StashBlockersDto;
  stashRenameAndApply: StashRenameApplyDto;
  stashShow: StashShowDto;
  stashDiff: FileDiffDto;
  stashPatch: PatchDto;
  stashCreateBranch: StashApplyOutcomeDto;
  resetTo: Snapshot;
  undoCommit: Snapshot;
  revert: Snapshot;
  cherryPick: Snapshot;
  dropCommit: Snapshot;
  dropCommitPaths: DropChangesDto;
  reword: Snapshot;
  merge: MergeOutcomeDto;
  rebaseState: RebaseStateDto;
  startRebase: Snapshot;
  rebaseContinue: Snapshot;
  rebaseSkip: Snapshot;
  rebaseAbort: Snapshot;
  markResolved: Snapshot;
  /** Same snapshot contract as `markResolved`: the tree and index both moved. */
  resolveByRemoval: Snapshot;
  stageHunks: Snapshot;
  /** Same snapshot contract as `stageHunks`: index content moves, nothing else does. */
  unstageHunks: Snapshot;
  /**
   * The one hunk-grain write that answers with an outcome rather than a snapshot:
   * refusal and confirmation arms carry data the panel has to show, and the snapshot
   * event fires only when a write actually ran (DESIGN.md D101).
   */
  revertHunks: RevertOutcomeDto;
  stageLines: Snapshot;
  /** Same snapshot contract as `stageLines`: the write moves index content, nothing else. */
  unstageLines: Snapshot;
  /** Same DTO as `diff`; only the pair being compared differs (HEAD vs index). */
  stagedDiff: FileDiffDto;
  /** Read half of the 3-way staging view; a refusal arrives as `unavailable`, not an error. */
  threeWayRead: ThreeWayReadDto;
  /** Write half: index-only, and the only staging write that reports what it applied. */
  threeWayStage: ThreeWayStageResultDto;
  continueOperation: Snapshot;
  abortOperation: Snapshot;
  conflictContent: ConflictContentDto;
  conflictDetail: ConflictDetailDto;
  saveResolution: Snapshot;
  editConflicts: ConflictEditOutcomeDto;
  autoApplyConflicts: ConflictAutoApplyDto;
  /** Read-only scan: no `Snapshot`, because nothing in the repo changed. */
  conflictScanBatch: ConflictScanDto;
  trustReport: TrustReportDto;
  acceptTrust: TrustReportDto;
  applyRepair: ConfigRepairResult;
  fsck: FsckResult;
  probeHostKey: HostKeyProbeDto;
  /** Null like `close`: the answer the user cares about is the dialog closing. */
  recordHostKey: null;
  /** Same DTO as the repository door; `remote` is always null (no remote name exists). */
  probeHostKeyUrl: HostKeyProbeDto;
  recordHostKeyUrl: null;
  undoState: UndoStateDto;
  undoLast: Snapshot;
  undoHistory: UndoHistoryDto;
  applyPatch: Snapshot;
  previewPatch: PatchPreviewDto;
  blame: BlameDto;
  fileHistory: CommitListDto;
  compare: CompareDto;
  compareLocal: CompareLocalDto;
  reflog: ReflogDto;
  worktreePatch: PatchDto;
  stagedPatch: PatchDto;
  commitPatch: PatchDto;
  identity: IdentityDto;
  setIdentity: OkDto;
  clone: CloneResultDto;
  gitConsole: ConsoleResultDto;
  pushPreview: PushPreviewDto;
  init: OpenRepositoryResultDto;
  assessEol: EolAssessmentDto;
  assessSpace: SpaceAdviceDto;
  applyEolFix: EolFixDto;
  jobsList: JobDto[];
  jobCancel: boolean;
  jobTrace: JobTraceDto;
  jobsCancelRepo: JobDto[];
  jobsCancelRepoReads: JobDto[];
}

/** Widens the command union so callers can name one variant's payload. */
export type RepoCommandOf<K extends RepoCommand['type']> = Extract<RepoCommand, { type: K }>;

// ---------------------------------------------------------------------------
// Settings — mirrors `core/src/settings.rs` (snake_case enum values).
// ---------------------------------------------------------------------------

export type SettingsTheme = 'light' | 'dark' | 'system';
export type LanguageMode =
  | 'zh_cn'
  | 'zh_tw'
  | 'en_us'
  | 'ja_jp'
  | 'ko_kr'
  | 'de_de'
  | 'fr_fr'
  | 'es_es'
  | 'ru_ru'
  | 'system';
export type Density = 'comfortable' | 'compact';
/**
 * High-contrast stance; mirrors `ContrastMode` (O6). `system` defers to
 * `prefers-contrast: more`, `standard` is an explicit refusal, `high` an explicit
 * request — three values because the two "off-looking" ones are different
 * decisions (settings.rs enum doc).
 */
export type ContrastMode = 'system' | 'standard' | 'high';
export type UpdateStrategy = 'ask' | 'merge' | 'rebase' | 'reset';
export type CredentialMode = 'keyring' | 'session';
export type HighlightLevel = 'lines' | 'words' | 'split_changes' | 'characters' | 'none';
export type DoubleClickAction = 'show_diff' | 'open_source';
/** Diff renderer; mirrors `DiffViewMode` (5.4 toolbar, 2.13.1 Diff). */
export type DiffViewMode = 'side' | 'unified';

export interface AppearanceSettings {
  theme: SettingsTheme;
  language: LanguageMode;
  fontSize: number;
  uiScale: number;
  density: Density;
  contrast: ContrastMode;
}

/** Support verdict for the system git; computed by the engine, never here. */
export type GitSupport = 'unsupported' | 'supported' | 'recommended';

/** Startup git probe (DESIGN.md 4.10): the executable in use and what it can do. */
export interface GitProbeDto {
  program: string;
  version?: string | null;
  verdict: GitSupport;
  minimum: string;
  recommended: string;
  errorKey?: string | null;
}
/** What the configured git can actually do; read from git itself (4.10). */
export interface GitCapabilitiesDto {
  lfsVersion?: string | null;
  sshCommand?: string | null;
  gpgFormat?: string | null;
  gpgProgram?: string | null;
  signingKey?: string | null;
  credentialHelpers: string[];
  wslDistro?: string | null;
}

export interface GitSettings {
  gitPath: string | null;
  autoFetchMinutes: number;
  autoFetchEnabled: boolean;
  updateStrategy: UpdateStrategy;
  autoApplyNonConflicting: boolean;
  /**
   * 「Push 被拒后自动更新」 (2.11.3): after a non-fast-forward refusal, update with
   * `updateStrategy` and push again without asking. Off by default because the two
   * recoveries behind it differ in ways the user cannot undo; it can never reach a
   * reset or a force (see `pushRecovery.recoveryPullStrategy`).
   */
  pushAutoUpdate: boolean;
  /**
   * Global default for the Update dialog's 「先暂存本地变更」. Off by default under
   * D48「凡是用户看不见的拉取，就不能取破坏性档位」: stashing relocates uncommitted
   * work into an entry that is invisible in the worktree. It is a setting rather
   * than dialog-only state so the user who always parks work asks once; the
   * checkbox stays the per-run escape hatch in both directions.
   */
  updateStashChanges: boolean;
  /**
   * Global default for the Update dialog's 「清理已删除分支」. Off for the same rule
   * as {@link updateStashChanges} and a stronger reason: a stash entry is
   * restorable, a deleted local branch may not be.
   */
  updateCleanDeleted: boolean;
  protectedBranches: string[];
  runHooks: boolean;
  /**
   * Global 「Git 文件监听」 default (4.4 「结合 git 自身的 `core.fsmonitor`」):
   * on, the engine lets Git run its own worktree watcher for this app's
   * spawns. Opt-in and off by default (`domain::watchlane::WATCHLANE_BY_DEFAULT`).
   * It does NOT speed up the changes list — that is computed in-process by the
   * gix lane, which ignores Git's watcher token — it speeds up only the
   * on-demand Ignored Files panel. The cost: while on, every opened repository
   * runs one extra background `git fsmonitor--daemon` process that does not
   * exit by itself; the app stops only daemons it started, when the tab
   * closes. Not a safety switch (the trust gate, 2.13.2, is that control).
   */
  fileWatch: boolean;
  /**
   * Global 「sign every commit」 default (2.13.1), read by the engine when a commit
   * carries no per-commit opinion. The per-commit `CommitOptionsDto.sign` wins over it.
   */
  signCommits: boolean;
  /** Reserved: consumed by the M5+ credential policy (Q3). */
  credentialMode: CredentialMode;
}

export interface DiffSettings {
  viewMode: DiffViewMode;
  whitespace: WhitespaceStrategy;
  highlight: HighlightLevel;
  contextLines: number;
  showWhitespaces: boolean;
  showLineNumbers: boolean;
  showIndentGuides: boolean;
  softWrap: boolean;
  alignChanges: boolean;
  /** 2.12.5 路径面包屑 (DESIGN.md 2.5); mirrors `DiffSettings::show_breadcrumbs`. */
  showBreadcrumbs: boolean;
  /**
   * Collapse unchanged stretches between hunks into one placeholder row
   * (DESIGN.md 5.4, D216); mirrors `DiffSettings::collapse_unchanged`.
   */
  collapseUnchanged: boolean;
  /**
   * Color the code with grammar tokens behind the change marks
   * (DESIGN.md D234); mirrors `DiffSettings::syntax_highlighting`.
   */
  syntaxHighlighting: boolean;
}

export interface ToolSettings {
  externalEditor: string | null;
  diffTool: string | null;
  mergeTool: string | null;
  terminal: string | null;
}

export interface BehaviorSettings {
  confirmDangerousActions: boolean;
  doubleClick: DoubleClickAction;
  restoreDiffTabs: number;
  /** 2.13.3 会话恢复开关; mirrors `BehaviorSettings::restore_session`. */
  restoreSession: boolean;
  /** 2.13.3 启动恢复的仓库标签数上限; mirrors `BehaviorSettings::restore_open_tabs`. */
  restoreOpenTabs: number;
  /** 4.7 打开仓库标签上限(超出按 LRU 挂起/关闭); mirrors `BehaviorSettings::max_open_repos`. */
  maxOpenRepos: number;
  /**
   * 2.10.4 提交前 CRLF 守卫的三态开关; mirrors `BehaviorSettings::crlf_guard`.
   * `undefined`/`null` = 跟随仓库自身配置, `true` = 一律询问, `false` = 关闭。
   * 三态不可压成布尔: "从没有选过" 与 "明确关闭" 是两件事。
   */
  crlfGuard?: boolean | null;
  /**
   * D119 提交前磁盘空间预检开关; mirrors `BehaviorSettings::space_guard`.
   * 两态而非三态: 磁盘剩余量没有对应的仓库级 git 配置, "跟随仓库" 会是一个
   * 设了却什么都不改的取值。默认开。
   */
  spaceGuard: boolean;
}

export interface PartialDiffSettings {
  viewMode?: DiffViewMode;
  whitespace?: WhitespaceStrategy;
  highlight?: HighlightLevel;
  contextLines?: number;
  showWhitespaces?: boolean;
  showLineNumbers?: boolean;
  showIndentGuides?: boolean;
  softWrap?: boolean;
  alignChanges?: boolean;
  /** mirrors `PartialDiffSettings::show_breadcrumbs`. */
  showBreadcrumbs?: boolean;
  /** mirrors `PartialDiffSettings::collapse_unchanged`. */
  collapseUnchanged?: boolean;
  /** mirrors `PartialDiffSettings::syntax_highlighting`. */
  syntaxHighlighting?: boolean;
}

export interface RepositoryOverrides {
  theme?: SettingsTheme;
  /** Explicit trust decision for repositories with executable config/hooks. */
  trusted?: boolean;
  updateStrategy?: UpdateStrategy;
  /** Per-repository 「Push 被拒后自动更新」, the same override record as the strategy it consumes. */
  pushAutoUpdate?: boolean;
  /**
   * Per-repository default for the Update dialog's 「先暂存本地变更」. Presence means
   * overridden (2.13.1「已覆盖」= presence, not difference), including when the value
   * happens to equal the global — the destructive tier keeps its 恢复全局 marker.
   */
  updateStashChanges?: boolean;
  /** Per-repository default for the Update dialog's 「清理已删除分支」. Same presence rule. */
  updateCleanDeleted?: boolean;
  protectedBranches?: string[];
  diff?: PartialDiffSettings;
  uiScale?: number;
}

/**
 * How often the app may ask its endpoint for a newer build (DESIGN.md 4.11
 * 「启动时静默检查更新（可关）」). Mirrors `SoftwareUpdateCheck` in
 * `core/src/settings.rs`; the three states are the engine's, not a UI convenience:
 * 「可关」 conflates "never call home" with "never offer", and the middle value is
 * the one a metered or monitored machine needs to keep receiving security patches.
 */
export type SoftwareUpdateCheck = 'automatic' | 'manual_only' | 'disabled';

/** Which releases this installation accepts; mirrors `SoftwareUpdateChannel`. */
export type SoftwareUpdateChannel = 'stable' | 'beta';

/**
 * Software-update preferences; mirrors `SoftwareUpdateSettings` in
 * `core/src/settings.rs` — a different struct from `GitSettings.updateStrategy`,
 * because "update" means the app here and the repository over there.
 */
export interface SoftwareUpdateSettings {
  check: SoftwareUpdateCheck;
  channel: SoftwareUpdateChannel;
  /**
   * 「跳过此版本」: the exact version that was declined, not a boolean. A new release
   * must be offered again, and a security patch published on the skipped line must
   * not be hidden by a flag that cannot name what it dismissed.
   */
  dismissedVersion: string | null;
}

export interface Settings {
  schemaVersion: number;
  appearance: AppearanceSettings;
  git: GitSettings;
  diff: DiffSettings;
  tools: ToolSettings;
  behavior: BehaviorSettings;
  softwareUpdate: SoftwareUpdateSettings;
  repositories: Record<string, RepositoryOverrides>;
}

export const SETTINGS_SCHEMA_VERSION = 1;

/** Defaults must match `core/src/settings.rs` exactly. */
/** Which local folder a privacy entry describes (`AppDirKind` in Rust). */
export type AppDirKind = 'config' | 'logs' | 'cache';

/** A directory the application writes into, resolved by the backend. */
export interface AppDirDto {
  kind: AppDirKind;
  path: string;
  /** Message key of the label for this directory. */
  labelKey: string;
}

/**
 * Open-flow DTOs — mirrors `core/src/domain/repo_locator.rs` (DESIGN.md 2.13.4).
 * The answer to "what is this path": a repository (at or above it), a folder of
 * candidate repositories, or a typed failure the error card maps to copy (5.10).
 */

/** Why the path yielded no repository (`DiscoveryReasonDto` in Rust). */
export type DiscoveryReasonDto =
  | 'not_found'
  | 'not_directory'
  | 'permission_denied'
  | 'not_found_below';

/** One chooser row: absolute path to open plus the label to show. */
export interface RepoCandidateDto {
  path: string;
  /** Path relative to the scanned folder, slash-separated — the row label. */
  relativePath: string;
  depth: number;
}

/**
 * `repo_discover` result. Negative outcomes arrive as the `failure` value, not
 * as an `ApiError` rejection, so the card renders typed copy instead of
 * guessing from an error string (see `src-tauri/src/discover.rs`).
 */
export type DiscoveryDto =
  | { type: 'repository'; root: string; levelsUp: number }
  | { type: 'container'; candidates: RepoCandidateDto[]; truncated: boolean }
  | { type: 'failure'; reason: DiscoveryReasonDto };

/**
 * Self-update DTOs (DESIGN.md 4.11 「更新与集成」) — hand-written mirrors of the
 * four types owned by `src-tauri/src/update.rs`, the same arrangement as
 * {@link DiffScenarioDto}: the shell owns them, so `check-bindings` does not scan
 * them and `api/bindings.ts` carries the generated half. They live here anyway
 * because `commands.ts` imports every wire type from this file, and a panel that
 * typed against `bindings.ts` would have two homes for wire types.
 */

/** Whether this installation may install an update by itself (`DeliveryDto`). */
export type DeliveryDto =
  | 'in_app'
  | 'system_package'
  | 'platform_unsupported'
  /**
   * This build carries no update channel of its own: the signing key and endpoint
   * are release inputs, and a build without them never registers the plugin. The
   * panel must not render a disabled 「检查更新」 and imply a setting is off.
   */
  | 'not_provisioned';

/**
 * Why a download or install stopped (`UpdateFailDto`). The three arms sort by
 * whether another press can help, which is the only thing the panel decides with
 * them: retry button, or an explanation and no button.
 */
export type UpdateFailDto = 'transport' | 'verification' | 'unavailable';

/**
 * One `update-progress` event (`UpdateProgressDto`), internally tagged on `type`.
 *
 * Every variant carries the version it is about, and consumers must compare it
 * against the version they are showing: two endpoint answers across a long download
 * are enough to make an 「安装」 button refer to a build nobody announced. Byte
 * counts are plain numbers — Rust declares them `f64` on the wire because specta
 * refuses `u64`, and an installer is orders of magnitude under 2^53 (see the field
 * comments in `update.rs`), so a progress ratio never sees rounding.
 */
export type UpdateProgressDto =
  | { type: 'started'; version: string; total?: number | null }
  | { type: 'progress'; version: string; downloaded: number; total?: number | null }
  | { type: 'finished'; version: string }
  | { type: 'installing'; version: string }
  | {
      type: 'failed';
      version?: string | null;
      kind: UpdateFailDto;
      /** False means the panel must not offer the retry it would otherwise show. */
      retryable: boolean;
    };

/**
 * The whole panel surface (`UpdateStatusDto`): 「有没有新版、能不能装、现在在做什么」,
 * answered by one object so the parts cannot disagree. Every update command returns
 * this rather than a narrower answer, including on failure paths that mean "nothing
 * new" — see `Lane::check`.
 */
export interface UpdateStatusDto {
  /** The running version, shown even when nothing else about updates works. */
  currentVersion: string;
  delivery: DeliveryDto;
  channel: SoftwareUpdateChannel;
  check: SoftwareUpdateCheck;
  /**
   * False means no request was sent, so the panel must not show a spinner or a
   * timestamp — nothing happened, which is different from "asked, nothing new".
   */
  checked: boolean;
  /** Full message key explaining why nothing was asked (`update.hold.*` / `update.check.*`). */
  held?: string | null;
  /**
   * Seconds until the *automatic* path may ask again. Reported even when the button
   * is enabled, because a manual press bypasses the wait: the panel may say
   * 「23 小时后自动检查」 beside a live button without contradicting itself.
   */
  nextCheckInSecs?: number | null;
  /** Unix seconds of the last attempt, stamped before the request (so a failure counts). */
  lastAttempt?: number | null;
  /** What the endpoint announced, when it announced anything. */
  announcedVersion?: string | null;
  /**
   * True only when there is something to act on: newer than the running version,
   * accepted by the channel, and not the version the user dismissed. The panel's
   * primary button follows this, never `announcedVersion`.
   */
  offered: boolean;
  /** Message key for why an announced version was not offered (`update.suppressed.*`). */
  suppression?: string | null;
  /** Free-text release notes from the manifest, already in the release's own language. */
  notes?: string | null;
  dismissedVersion?: string | null;
  /** The version whose bytes are arriving right now, if any. */
  downloading?: string | null;
  /** The version parked on disk, signature verified, awaiting 「安装并重启」. */
  downloadedVersion?: string | null;
}

export function defaultSettings(): Settings {
  return {
    schemaVersion: SETTINGS_SCHEMA_VERSION,
    appearance: {
      theme: 'system',
      language: 'system',
      fontSize: 13,
      uiScale: 1,
      density: 'compact',
      // Mirrors `AppearanceSettings::default` in core/src/settings.rs: `system`
      // is "the user never chose", so a fresh UI document agrees with a fresh
      // engine document and with a pre-O6 settings.json read through the
      // container default (settings.rs `pre_high_contrast_settings_json_follows_the_system`).
      contrast: 'system',
    },
    git: {
      gitPath: null,
      autoFetchMinutes: 20,
      autoFetchEnabled: true,
      updateStrategy: 'ask',
      autoApplyNonConflicting: true,
      pushAutoUpdate: false,
      // Both Update defaults are `false` in `GitSettings::default`; D48 keeps the
      // destructive tier of an update behind a click the user can see.
      updateStashChanges: false,
      updateCleanDeleted: false,
      protectedBranches: [],
      runHooks: true,
      // Off in `GitSettings::default` (derived from `WATCHLANE_BY_DEFAULT`): the
      // watcher costs one `git fsmonitor--daemon` process per opened repository
      // and only speeds up the Ignored Files panel, so it stays opt-in.
      fileWatch: false,
      signCommits: false,
      credentialMode: 'keyring',
    },
    diff: {
      viewMode: 'side',
      whitespace: 'do_not_ignore',
      highlight: 'words',
      contextLines: 3,
      showWhitespaces: false,
      showLineNumbers: true,
      showIndentGuides: false,
      // Q4: soft wrap ships on, mirroring `DiffSettings::default` in
      // core/src/settings.rs. A stored `false` from an earlier build or a
      // repository override stays explicit: `effectiveDiff` only overlays keys
      // that are present in `repositories[...].diff`.
      softWrap: true,
      alignChanges: true,
      showBreadcrumbs: true,
      // `DiffSettings::default` ships gap collapsing on (D220): the placeholder
      // row names its line count and expands on click, and the first release's
      // opt-in made the feature invisible enough to be reported as missing.
      collapseUnchanged: true,
      // Grammar coloring ships on (D234); the engine itself lazy-loads.
      syntaxHighlighting: true,
    },
    tools: { externalEditor: null, diffTool: null, mergeTool: null, terminal: null },
    behavior: {
      confirmDangerousActions: true,
      doubleClick: 'show_diff',
      restoreDiffTabs: DEFAULT_RESTORE_DIFF_TABS,
      restoreSession: true,
      restoreOpenTabs: DEFAULT_RESTORE_OPEN_TABS,
      maxOpenRepos: DEFAULT_MAX_OPEN_REPOS,
      // `BehaviorSettings::default` ships the disk advisory on; `crlfGuard` is
      // deliberately left out here because its default is "follow the repository".
      spaceGuard: true,
    },
    softwareUpdate: {
      // Mirrors `SoftwareUpdateSettings::default`: automatic on stable with
      // nothing dismissed. A missing `softwareUpdate` block in a pre-4.11
      // settings.json deserializes to these same values through the struct's
      // `#[serde(default)]`, so a fresh UI document and an upgraded one agree.
      check: 'automatic',
      channel: 'stable',
      dismissedVersion: null,
    },
    repositories: {},
  };
}
