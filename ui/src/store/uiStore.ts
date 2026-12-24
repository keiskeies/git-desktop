import { create } from 'zustand';
import type { ApiError, AutoMergeDto, CheckoutBlockedDto, CompareMode, RebaseEntryDto, StashApplyOutcomeDto, StashDto } from '../api/types';
import type { FailureContext } from '../lib/recoveryOps';

/**
 * `repository` is the per-repository override tab (2.13.1 作用域). `updates` is
 * DESIGN.md 4.11 「更新与集成」: it owns its own engine round-trips (check /
 * download / install), which is why it is a section rather than a row inside
 * `behavior` — a section may hold async state, a row may not. `licenses` is
 * DESIGN.md 4.10 第三方声明: a read-only browse page whose data lazy-loads from
 * the generated manifests, so it stays its own section (lazy chunk) rather than
 * a row of an eagerly bundled tab.
 */
export type SettingsSection =
  | 'appearance'
  | 'git'
  | 'diff'
  | 'tools'
  | 'behavior'
  | 'updates'
  | 'privacy'
  | 'repository'
  | 'licenses';

/**
 * Dialog requests shared by the title bar, branch tree, palette and status bar.
 *
 * One variant per dialog, and `UiState.dialog` holds one at a time, so a dialog is
 * structurally unable to open on top of another. Code that wants to show something while
 * a dialog is open reports it as a toast instead (`lib/pullReport.tsx`).
 */
export type DialogRequest =
  | { kind: 'update'; remote?: string | null; branch?: string | null }
  | { kind: 'push'; branch?: string; remote?: string | null; upToHere?: string | null }
  /**
   * Clone dialog. `url` pre-fills the remote field — the only reason it exists is
   * `git-desktop clone <url>` (2.13.4), where the user has already typed the URL and
   * retyping it in a dialog would be a pure tax.
   */
  | { kind: 'clone'; url?: string | null }
  /**
   * Initialize-repository dialog (2.10.4 「不是 Git 仓库 → 初始化仓库」). Like clone it
   * takes no context: the folder is chosen with the OS picker inside the dialog, and
   * the engine classifies it (already-a-repo included) — see InitRepoDialog.
   */
  | { kind: 'initRepo' }
  | { kind: 'remotes' }
  | { kind: 'settings'; section?: SettingsSection }
  | { kind: 'newBranch'; at?: string | null; name?: string }
  | { kind: 'renameBranch'; name: string }
  | { kind: 'createTag'; at?: string | null; name?: string }
  | { kind: 'setUpstream'; branch: string }
  /**
   * Stash dialog (2.14.1). `paths` is the caller's current selection in the
   * changes list, and `scope` is the scope the *entry point* means: the toolbar
   * button parks the whole working tree, while the file context menu means the
   * rows the user clicked. Both are needed because the dialog offers either —
   * passing only the selection would silently widen a right-click "Stash
   * Changes…" into a full-tree stash whenever the user changed their mind.
   */
  | { kind: 'stash'; defaultMessage?: string; paths?: string[]; scope?: 'all' | 'selected' }
  /** One stash entry's file list, opened by double-click (2.14.1 列表「双击看 diff」). */
  | { kind: 'stashEntry'; entry: StashDto }
  /** Create Branch from Stash, which moves HEAD (2.14.1 操作). */
  | { kind: 'stashCreateBranch'; entry: StashDto }
  /** Creates a linked working copy (2.9.2); takes no context — the target is picked in the dialog. */
  | { kind: 'worktreeAdd' }
  | { kind: 'identity'; retry?: () => void }
  /**
   * HTTPS credential prompt after an auth failure. `remote` comes from
   * `ApiError.remote` (absent when the failure did not name one); `retry`
   * re-runs the exact operation that failed, following the identity precedent.
   */
  | { kind: 'credential'; remote?: string | null; retry?: () => void }
  | { kind: 'commitAuthor' }
  /**
   * Branch/revision compare (2.14.2). `mode` is the dot-mode the dialog opens in,
   * defaulting to three-dot.
   *
   * A field rather than a second `kind` because both spellings are the same
   * question — "what is between these two revisions" — answered by the same read,
   * title, file list and paging; only the starting toggle differs. That is the
   * opposite of `compareLocal`, which shares no read, no column and no toggle with
   * this one and is therefore its own variant.
   *
   * It exists because the incoming summary (DESIGN.md 2.10.1 「更新后在 Log 顶部显示
   * incoming 摘要」) names two commits and a count computed as "reachable from the
   * second, not from the first" — literally the two-dot range. Opening that 「查看」
   * in three-dot mode would run `merge-base(base, tip)` and list a different set of
   * commits beside a number the strip got from `base..tip`: the strip would promise
   * 5 and the dialog would show 4 whenever the tip was behind an earlier merge base.
   */
  | {
      kind: 'compare';
      left: string;
      right: string;
      leftLabel?: string;
      rightLabel?: string;
      mode?: CompareMode;
    }
  /**
   * Commit-vs-local-checkout compare (DESIGN.md 2.14.2). A sibling `kind` rather
   * than a flag on `compare`, the way `threeWayStage` is one from `conflict`:
   * every variant here is told apart by `kind`, and the two compares share
   * almost nothing — branch compare pairs two revisions with a dot-mode toggle
   * and a commit column, this one is one fixed read (commit → working tree)
   * whose other side the engine resolves and names (`CompareLocalDto`).
   * A `local: true` field would push every consumer to re-check the flag
   * before touching `left`/`right`.
   */
  | { kind: 'compareLocal'; rev: string }
  /** Three-way conflict editor (2.9.2). */
  | { kind: 'conflict'; path: string }
  /**
   * Region-shaped staging across index and worktree (DESIGN.md 2.11.2, the advance of
   * 2.9.1's line staging). One `path` and nothing else: the partition, the three
   * versions and every refusal reason come back from the read, so a caller cannot
   * pre-empt the engine's answer by passing a preview.
   *
   * A separate `kind` from `conflict` even though both are three-pane, because they
   * answer different questions and share no code path: the conflict editor writes the
   * file (and refuses unmerged paths never — it is the only thing that resolves them),
   * this one writes the index and is refused *by* unmerged paths. Merging the two
   * would mean one dialog that guesses which lane a path belongs to.
   */
  | { kind: 'threeWayStage'; path: string }
  /** Interactive rebase prepared from a Log range (2.9.2). */
  | {
      kind: 'interactiveRebase';
      upstream: string;
      entries: RebaseEntryDto[];
      /** True when the Log has more pages than the range could load. */
      truncated: boolean;
    }
  | { kind: 'fileHistory'; path: string }
  | { kind: 'reflog' }
  | { kind: 'applyPatch'; path?: string | null }
  /**
   * Ignore-file body editor (2.11.1 「编辑入口」, gap ④).
   *
   * The request carries an *address*, not a path: the file being edited is not
   * necessarily a worktree row — `.git/info/exclude` is filtered out of the
   * untracked listing on purpose — so only the engine's address grammar names
   * both lanes. Call sites go through `lib/ignoreAddress`, which is what proves
   * the spelling is one the engine can parse (global excludes file reports
   * "not addressable" there and offers no row at all).
   *
   * `originPath` is display-only: it says which ignored row opened this file.
   */
  | { kind: 'ignoreFile'; address: string; originPath?: string | null }
  | { kind: 'operationHistory' }
  | { kind: 'gitConsole' }
  /**
   * A failure the engine says can be acted on (2.10.4 「可执行动作」). Only opened
   * through `offerRecovery`, which is what decides whether a failure is worth a
   * modal at all — a call site that opens this directly would bypass the rule that
   * "recognised but nothing to do" stays a toast.
   *
   * The recovery itself is *not* stored: `recoveryOps.descriptorFor` re-derives it
   * from `error.recovery` plus this context, so the store keeps data rather than a
   * closure over the caller's state. That is deliberate — a stored closure inside a
   * store entry survives a hot reload holding a stale repository id, whereas a
   * re-derived one cannot lie about which run it belongs to.
   *
   * Call sites are the *chrome* surfaces — palette actions, toolbar/menu commands,
   * the commit panel — where a modal is the only place left to put the diagnosis.
   * A dialog whose own submit fails keeps its inline error line instead: the slot
   * is single, so swapping in a diagnosis would hide the form the user is filling
   * and reset it on the way back (the `open`-guarded reset effect). Their recovery
   * affordances are already inline (PushDialog's rejected panel, the pull strategy
   * rows), which is why `FailureContext.callerOwnsRecovery` exists.
   *
   * `requestId` is the 「诊断编号」 of DESIGN.md 4.12.4: the id `api/commands.ts`
   * minted for the failed request, which the shell logged as `request_id=` on the
   * same dispatch. It is a field of the *slot*, deliberately not of `ApiError` —
   * `ApiError` mirrors the engine's serialized error DTO byte-for-byte (`types.ts`
   * is generated against it, `toApiError` rebuilds only its own fields), while the
   * id is a transport fact this UI minted and the engine never echoes back. Only
   * `offerRecovery` — the sole writer of this variant — fills it, via
   * `failureRequestId`, so a slot without one is a failure that never crossed the
   * instrumented funnel and the dialog simply withholds the line.
   */
  | { kind: 'failure'; error: ApiError; context?: FailureContext; requestId?: string }
  /**
   * A checkout the engine refused because it would overwrite local work
   * (2.10.4); `plan` is the capped list the dialog shows.
   */
  | { kind: 'checkoutBlocked'; name: string; plan: CheckoutBlockedDto }
  /**
   * A stash apply/pop the engine refused before spawning git, because an
   * untracked entry would be overwritten (2.14.1). `blocked` is the engine's
   * refusal arm whole — capped path list, true total, truncation flag and the
   * `stash@{N}` label — for the same reason `checkoutBlocked` carries its plan:
   * the three count facts only stay honest together, and a dialog re-deriving
   * any of them is how the copy starts lying when the engine's cap moves.
   *
   * `pop` picks the title verb, nothing else: both lanes refuse for the same
   * reason and the dialog offers the same one retry, so the retry re-runs the
   * verb the user first pressed rather than a stored closure (the `failure`
   * variant above documents why closures do not live in this store).
   */
  | { kind: 'stashBlocked'; entry: StashDto; pop: boolean; blocked: Extract<StashApplyOutcomeDto, { type: 'blocked' }> }
  /**
   * SSH host-key decision (2.11). The dialog owns its engine calls, and which
   * calls those are follows from which identifier this carries: `repoId` →
   * `probeHostKey`/`recordHostKey` (a remote *name* resolved inside a
   * repository), `url` → `probeHostKeyUrl`/`recordHostKeyUrl` (a repo-less clone
   * refusal, where the address is all there is). `remote` is the remote the
   * failure named; `null` means the caller does not know one and the engine
   * resolves its own default — which is why the UI never mints `"origin"` here.
   *
   * 更正（第 98 轮）：本条原先据此声明「单 `dialog` 槽在结构上保证了 2.11 的一次
   * 一个主机密钥接受」。那句话只对了一半——克隆对话框失败时表单里的 URL、目标目录和
   * 凭据字段都得留着，而打开这个槽会把 `{ kind: 'clone' }` 整个换掉，所以
   * `CloneDialog` 自己就地渲染一个指纹对话框（见其 `hostKeyUrl` 状态）。因此
   * 「一次一个」是约定而不是类型保证：同一时刻仍只可能有一个指纹写入口被用户触到
   * （接受按钮单飞由 `busy` + `acceptPlanOf` 保证），但槽不再独占它。
   */
  | { kind: 'hostKey'; repoId: string | null; url?: string | null; remote?: string | null }
  /**
   * Free-text comparison-baseline picker (DESIGN.md 2.3 header control). The
   * dialog only *picks* a revspec: it asks the engine to prove the spec resolves
   * and then hands the choice to the diff store — the diff itself is re-fetched
   * by the tab that opened the dialog, which owns the refresh, the exclusions and
   * the reported baseline. So the request needs no identity beyond which
   * repository and file the pick addresses. Which *tab* is written to is
   * deliberately absent: the pick belongs to whichever worktree tab is showing,
   * and the tab can change while the modal is open — `BaselineDialog` re-reads
   * the active tab at submit time and refuses to write if it moved on.
   */
  | { kind: 'diffBaseline'; repoId: string; path: string }
  /**
   * The files an inbound merge resolved without help (DESIGN.md 2.10.1 「已自动合并 N 个
   * 文件」+ [查看]).
   *
   * Carries the DTO instead of a repo id because the list is a property of *that run*,
   * not of the repository: opening it by id would mean re-deriving the tally after the
   * fact — which the engine cannot do once HEAD has moved — and would show the next
   * pull's answer under this pull's toast. It also means the dialog makes no call at
   * all, so it cannot fail, be slow, or need a loading state for a list that is already
   * in memory. The engine's cap and `truncated` flag travel with it, so the dialog
   * admits what it is not showing (`lib/pullReport.tsx::unlistedMergedPaths`).
   */
  | { kind: 'pullMerged'; merged: AutoMergeDto };


interface UiState {
  dialog: DialogRequest | null;
  openDialog: (request: DialogRequest) => void;
  closeDialog: () => void;
}

export const useUiStore = create<UiState>((set) => ({
  dialog: null,
  openDialog: (request) => set({ dialog: request }),
  closeDialog: () => set({ dialog: null }),
}));
