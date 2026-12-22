/**
 * Copy for the `sync` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const sync_en = {
        updateTitle: 'Update Project',
        updateMenu: 'Update (Pull)…',
        pushMenu: 'Push…',
        target: 'Target',
        noUpstreamHint: 'No upstream configured; the current branch is used',
        strategyMerge: 'Merge',
        strategyRebase: 'Rebase',
        strategyReset: 'Reset',
        // The group also holds the hooks switch, which is not a merge flag: it rides the
        // subcommand and so applies to a rebase as well. Naming the group after the dialog
        // keeps the accessible name true for every row in it.
        updateOptions: 'Update options',
        ffOnly: 'Fast-forward only',
        ffOnlyDesc: 'Fail instead of creating a merge commit',
        noFf: 'No fast-forward',
        noFfDesc: 'Always create a merge commit',
        squash: 'Squash',
        squashDesc: 'Apply changes without recording a merge',
        // 「Review before committing」, not 「No commit」: the checkbox is a promise about
        // *when* the merge commit appears, and the user is the one who makes it. A negated
        // flag name would read as "this update will not commit anything", which is untrue
        // for the fast-forward this group's own 「仅快进」 row exists for.
        noCommit: 'Review before committing',
        noCommitDesc: 'Leave the merged files staged; you make the merge commit',
        // Names the switch the settings page already shows (「Run Git hooks」), not a subset
        // of it: the tick silences the rebase arm's roster too — measured on git 2.56
        // `.tmp/pullhooks-1212/out.log`, where the option the engine splices silenced all
        // eleven hooks the rebase pull fires (P4 against P6) — so a 「Skip merge hooks」
        // label would understate what a rebase update actually skips.
        skipHooks: 'Skip Git hooks',
        // Names git's own hook names because the audience for a hook-skipping checkbox is
        // the person who wrote the hook. The breadth is measured, not assumed: the option
        // silences all four hooks a divergent merge pull fires (`.tmp/pullhooks-1212/`
        // out.log P1 against P3) and everything the rebase arm fires (P4 against P6), so
        // the old promise that "other hooks still run" is now inverted copy. What it does
        // claim is scoped to *this update*: hooks outside the update's own operation
        // belong to their own surfaces, and promising the repository stays silent after
        // the run would overstate one checkbox.
        skipHooksDesc: 'None of the repository\'s own hooks run for this update: not pre-merge-commit, prepare-commit-msg, commit-msg or post-merge on a merge, and not the per-commit hooks a rebase fires',
        // The reset leg of this group's own 「Reset」 strategy is fetch + hard reset, and
        // that leg was measured to fire only the plumbing pair (`post-index-change`,
        // `reference-transaction`) which the switch does not and cannot silence
        // (`domain::hooks`' `HOOK_EXEMPT_VERBS`). The row is therefore grey for reset for
        // the one reason that is about the *leg*, not the user: there is no hook surface
        // here for the tick to act on. The tooltip is the only place a disabled row can
        // say so; an unexplained grey box reads as the app refusing a decision.
        skipHooksReset: 'Reset only fetches and moves the branch, which runs none of the hooks this switch controls',
        flagsMergeOnly: 'Merge-only options',
        // `{{conflicts}}`, not `{{count}}`: `lib/pullReport.tsx` is the only producer of
        // this sentence and it names the number after what it counts, because the sibling
        // :388 sentence puts a *second* number in the same breath. `count` would also
        // read as i18next's plural driver, which this bare key does not use.
        // 「Update completed with」, not 「Updated with」: these four keys are the four
        // answers to one question — 「what did my update do?」 — and the number is the only
        // thing that should differ between them. A sentence that opens with its own verb
        // makes the reader re-parse which operation is being reported. The trailing
        // 「Resolve them before committing」 is what keeps 「completed」 honest: the refs
        // moved, and this names the work that is left.
        pullConflicts: 'Update completed with {{conflicts}} conflicted file(s). Resolve them before committing.',
        pullDone: 'Update completed',
        // 「提交前先检查」 stopped the run before its merge commit, so this is the one
        // inbound sentence that must *not* open with 「Update completed」: the refs have not
        // moved, the tree is staged, and `ConflictBanner` is already showing 「合并进行中」
        // beside a sentence that said "completed" would flatly contradict. Two stems rather
        // than one key with an optional number, because i18next falls back to `_other` when
        // `count` is absent — and 「files to review」 with no number in front of it is the
        // lying zero `lib/pullReport.tsx` exists to prevent. The numberless stem is not
        // dead code: the gix read lane has no commit→commit diff, so a withheld merge can
        // arrive with no measurement at all (see `AutoMergeDto`).
        pullPending_one: 'Merge left staged: {{count}} file to review before committing.',
        pullPending_other: 'Merge left staged: {{count}} files to review before committing.',
        pullPending: 'Merge left staged, waiting for you to review and commit.',
        // The auto-merge tally (DESIGN.md 2.10.1/:388). Three sentences, not one with
        // optional halves, because the two spec rows ask for different claims: a clean
        // run states one number and offers the list, a partially conflicted run states
        // both numbers in one breath (`lib/pullReport.tsx` picks between them and never
        // prints a zero it cannot support). The wording mirrors the engine's partition:
        // the two counts are files the run *touched*, not two independent tallies.
        pullAutoMerged_one: 'Update completed, {{count}} file auto-merged',
        pullAutoMerged_other: 'Update completed, {{count}} files auto-merged',
        // A tally, not a sentence about a noun: two bare numbers, which is what :388
        // writes (「自动合并 3，冲突 2」) and the only English shape that does not have to
        // make one noun agree with two counts. No `_one`/`_other` for the same reason.
        pullAutoAndConflicts: 'Update completed, {{merged}} auto-merged, {{conflicts}} conflicted. Resolve the conflicts before committing.',
        // :387 writes the button as [查看]; kept to one word so it sits beside the count
        // instead of after it. `stash.view` says 「查看文件」 because its row has no other
        // context — here the toast has already named the files.
        pullViewMerged: 'View',
        // The list behind 「查看」. Read-only (2.12.7): the merge is finished and the
        // files are staged, so the next move belongs to the Change List.
        pullMerged: {
          title: 'Auto-merged files',
          intro: 'These files came in from the remote and merged with your work without needing a decision.',
          pathsLabel_one: '{{count}} file auto-merged',
          pathsLabel_other: '{{count}} files auto-merged',
          morePaths_one: 'and {{count}} more file',
          morePaths_other: 'and {{count}} more files',
          stagedHint: 'They are already staged; the Change List lets you commit them or take any of them back out.',
          done: 'Done',
        },
        // The fetch sentence itself comes from the engine (fetch.* in engineMessages.ts);
        // these two lines only label the remote names underneath it. Failed and unreached
        // are separate because a remote that was never contacted has no proven problem, so
        // it must not be worded as one.
        fetchFailedRemotes: 'Failed: {{names}}',
        fetchUnreachedRemotes: 'Not contacted: {{names}}',
        // Update Project beyond the strategy radios (DESIGN.md 2.9.7 「是否 stash
        // 本地变更 / 是否清理已删除分支」). The title and the run button reuse
        // `updateTitle` and `shell.update`; the strategy labels reuse the
        // `strategy*` keys above — the inbound modes are the same choice as the
        // Pull dialog's. Flat `update*` names also keep these clear of the
        // engine's `sync.update.<snake_case>` error keys (the shadow rule).
        updateStashChanges: 'Stash local changes',
        updateStashChangesDesc: 'Set your uncommitted changes aside for the update and put them back afterwards',
        // `UpdatePreviewDto::will_stash` is false only when the worktree is clean, so this is a
        // fact about the repository rather than a limitation of the app. It still has to be said:
        // a greyed checkbox with no reason reads as "the app will not let me", and the user goes
        // looking for a setting that does not exist.
        updateStashNothing: 'There are no uncommitted changes to set aside',
        // The counts come from the preview, not from the change tree the dialog
        // happened to open with — `UpdatePreviewDto` reads both halves from one
        // snapshot so the numbers cannot drift from what the tree shows.
        updateStashTracked_one: '{{count}} tracked file will be set aside',
        updateStashTracked_other: '{{count}} tracked files will be set aside',
        // `UpdatePreviewDto::untracked` counts the files the park leaves alone
        // (2.10.2 Smart Checkout's decision: `stash push -u` would capture
        // collisions that belong to the incoming branch). The sentence has to say
        // "stays", not "included" — a checkbox described as covering more than it
        // does is the one lie this dialog cannot tell, because the user is about to
        // let the update overwrite exactly those files.
        updateStashUntracked_one: '{{count}} untracked file stays where it is',
        updateStashUntracked_other: '{{count}} untracked files stay where they are',
        // The consequence the count alone cannot carry: an unparked untracked file
        // is still a path the incoming branch can occupy, so it can stop the update
        // before any stash is involved. Naming it here is what turns the next
        // refusal (`sync.update.pull_failed` quoting the path) from a mystery into
        // something the user already read about.
        updateStashUntrackedNote: 'Untracked files are not set aside, so an incoming branch that adds one of them can still stop the update',
        updateCleanDeleted: 'Clean up deleted branches',
        updateCleanDeletedDesc: 'Remove local branches whose remote branch has been deleted',
        // Candidate rows the checkbox will not touch, kept visible so the list
        // explains its own gaps. The engine keys in sync.update.* are the
        // post-run report; these label the rows before anything runs.
        updateCleanRowProtected: 'Protected branch — kept',
        updateCleanRowCurrent: 'Currently checked out — kept',
        // The overflow line for "this list is shorter than the answer". Two drivers,
        // one sentence: the preview caps its candidates (MAX_CLEANUP_CANDIDATES, with
        // `candidate_total` carrying the real size) and the result report caps its
        // individually-named skipped rows (UPDATE_REPORT_MAX_ROWS in
        // lib/updateReport.tsx). Both are "and N more", so they share the key rather
        // than keeping two copies that can drift in wording.
        updateCleanMore_one: 'and {{count}} more',
        updateCleanMore_other: 'and {{count}} more',
        updateCleanEmpty: 'No local branch has a deleted remote branch',
        // The dialog-side sibling of sync.update.prune_unavailable: there the
        // sentence explains a report, here it warns that the list being shown
        // may be incomplete — Git could not be asked which refs are gone.
        updateCleanPruneWarning: 'Git could not be asked which remote-tracking refs are stale, so this list may be incomplete',
        // The read behind the two extra checkboxes failed, so they have no answer to show. The pull
        // itself stays runnable (see the dialog), which is why this explains a gap instead of
        // refusing the dialog; the engine's own sentence travels above it as the reason.
        updatePreviewUnavailable: 'The update preview could not be read, so these options are unavailable',
        // Result summary: one sentence per number the cleanup report carries.
        updateResultDeleted_one: '{{count}} branch deleted',
        updateResultDeleted_other: '{{count}} branches deleted',
        updateResultPruned_one: '{{count}} remote-tracking ref pruned',
        updateResultPruned_other: '{{count}} remote-tracking refs pruned',
        updateResultSkipped_one: '{{count}} branch skipped',
        updateResultSkipped_other: '{{count}} branches skipped',
        // A skipped row names itself and carries the engine's own reason
        // (`sync.update.skip_*`, reached through lib/updateReport's mapping). The
        // separator is an em dash rather than a colon because the reason is a whole
        // sentence — "the branch is on the protected-branch list" — and
        // "branch: because…" reads like a key/value pair, not a line you scan.
        updateResultSkipRow: '{{branch}} — kept: {{reason}}',
        // The reason-free twin. `UpdateCleanupEntryDto.skip` is nullable in the wire
        // type, so a row with no reason is representable; printing the branch alone is
        // honest where supplying a cause would be a guess (lib/updateReport.tsx
        // `updateSkipReasonKey`).
        updateResultSkipBare: '{{branch}} — kept',
        // Branches whose remote-tracking ref *this* run's prune removed. They were not
        // candidates when the dialog was read, so the deleted count can be larger than
        // the list the user saw — which looks like a bug unless the report says where
        // the extra rows came from. Worded as "not in the list", never as "deleted":
        // a newly eligible branch can equally well turn up in the skipped lines.
        updateResultNewlyGone: '{{names}} only became eligible when this run pruned, so they were not in the list above',
        pushTitle: 'Push',
        pushUpToHere: 'Push All up to Here',
        pushPreview: 'Commits to push',
        pushPreviewEmpty: 'Nothing to push',
        // Plural forms carry the page size: the panel passes `count` so the
        // number it shows can never drift from the page it requested
        // (`PUSH_PREVIEW_LIMIT`), which is the whole point of the hint.
        pushPreviewMore_one: 'Only the newest {{count}} commit is listed',
        pushPreviewMore_other: 'Only the newest {{count}} commits are listed',
        // 2.11.3 「作者不同标 `*`」. The glyph itself stays in the markup because
        // DESIGN.md fixes it; what is localised is what it means, which the row's
        // tooltip and the legend under the list share.
        pushPreviewForeignMark: 'Authored by {{name}}, not you',
        pushPreviewForeignLegend: '* Authored by someone else',
        branchLabel: 'Branch',
        remoteLabel: 'Remote',
        noRemotes: 'No remotes configured',
        // DESIGN.md 2.11.1 (remote-management row): the empty remote list must
        // name its own way out. The button opens the existing Manage Remotes
        // dialog — see PushDialog's empty-state comment for the single-slot
        // swap semantics. The ellipsis is the app's established "opens a
        // dialog" signal (lib/gitMenuOps.ts header, syncMenuEntries).
        configureRemote: 'Configure Remote…',
        pushFlags: 'Push options',
        setUpstream: 'Set upstream',
        setUpstreamDesc: 'Remember the remote branch as the upstream',
        forceWithLease: 'Force with lease',
        forceWithLeaseDesc: 'Risk: rewrites the remote branch, but aborts if it moved meanwhile',
        tagsLabel: 'Push tags',
        tagsNone: 'None',
        tagsAll: 'All',
        tagsCurrent: 'Current branch',
        pushDone: 'Pushed {{branch}}',
        pushNoUpstream: 'No upstream configured. Run: {{command}}',
        pushRejectedTitle: 'Push rejected',
        pushRejectedBody: 'The remote has commits you do not have yet. Update the branch, then push again.',
        pushRejectedRebase: 'Fetch & rebase, then push',
        pushRejectedMerge: 'Fetch & merge, then push',
        pushRejectedForce: 'Force with lease',
        pushRejectedApply: 'Update and push',
        forceNotEnabled: 'not enabled in the push options',
        // 「记住此选择」 (DESIGN.md 2.11.3, 2.11.3). The two descriptions are the honest version of
        // DESIGN.md's 「可记住选择」: the checkbox says which document it writes to
        // before the user clicks, because the settings page calls the same pair
        // "Global" / "This repository" and an unlabelled "remember" reads as
        // app-wide when it may be per-repository (see pushRecovery.rememberScope).
        pushRejectedRemember: 'Remember this choice',
        pushRejectedRememberGlobal: 'Use it as the update strategy for repositories without their own setting',
        pushRejectedRememberRepo: 'This repository has its own update strategy, so only it changes',
        pushRejectedRememberNoForce: 'Rewriting the remote branch stays a per-push decision',
        // 「Push 被拒后自动更新」 in flight (2.11.3). The shortcut asks nothing, so this
        // line is the only thing the user sees of a history-changing action; it names
        // the strategy actually used rather than the configured one, because the two
        // differ for a reset repository.
        pushAutoUpdating: 'Remote has newer commits — updating with {{strategy}} and pushing again',
        pushRejectedRememberGroup: 'Choices to keep',
        pushRejectedAutoUpdate: 'Update and retry automatically next time',
        pushRejectedAutoUpdateGlobal: 'Ask no further questions for repositories without their own setting',
        pushRejectedAutoUpdateRepo: 'This repository has its own setting, so only it changes',
      };

export const sync_zh = {
        updateTitle: '更新项目',
        updateMenu: '更新（拉取）…',
        pushMenu: '推送…',
        target: '目标',
        noUpstreamHint: '未配置上游，使用当前分支',
        strategyMerge: '合并',
        strategyRebase: '变基',
        strategyReset: '重置',
        // 与上方 en 块同义：这一组里除了合并专属的开关，还有对变基同样生效的 hooks 开关，
        // 所以组名按对话框命名，不按其中一个开关命名。
        updateOptions: '更新选项',
        ffOnly: '仅快进',
        ffOnlyDesc: '无法快进时直接失败，不生成合并提交',
        noFf: '禁止快进',
        noFfDesc: '始终生成合并提交',
        squash: '压缩',
        squashDesc: '只应用改动，不记录合并',
        // 与 en 同一取向：说的是"合并提交什么时候出现"，而不是"这次不提交"。写「不提交」
        // 会被读成整次更新都不产生提交，而本组「仅快进」那种快进恰恰就是要提交的。
        noCommit: '提交前先检查',
        noCommitDesc: '合并结果留在暂存区，合并提交由你创建',
        // 直接点名设置页那枚「运行 Git hooks」开关，而不是它的一个子集：这个勾选同样作用
        // 在变基分支上——git 2.56 实测（`.tmp/pullhooks-1212/out.log`）引擎拼接的选项把
        // 变基拉取触发的十一个 hooks 全部压掉（P4 对 P6）——再写「跳过合并 hooks」就会
        // 少报变基更新实际跳过的东西。
        skipHooks: '跳过 Git hooks',
        // 仍用 git 自己的 hook 名：会去看这个勾选框的人就是写 hook 的人。宽度是测出来的：
        // 该选项压掉分叉合并拉取触发的全部四个 hook（`.tmp/pullhooks-1212/` out.log P1 对
        // P3），也压掉变基分支触发的全部（P4 对 P6），旧文案"其余 hooks 照常执行"如今是
        // 反的。它承诺的范围也只到"本次更新"为止：更新自身的操作之外，hooks 归各自的
        // 入口管，一句"仓库之后也不会再执行代码"是一枚勾选框给不起的过头承诺。
        skipHooksDesc: '本次更新不执行仓库自身的任何 hooks：合并时的 pre-merge-commit、prepare-commit-msg、commit-msg、post-merge，以及变基逐提交重放触发的那些，全部跳过',
        // 本组「重置」策略走的是获取加硬重置，而那条腿实测只触发管线对
        // （`post-index-change`、`reference-transaction`），本开关控制不了、也不该控制它们
        // （`domain::hooks` 的 `HOOK_EXEMPT_VERBS`）。于是这一行只在重置下变灰，理由是
        // "这条腿没有可作用的 hook 面"，与用户无关。悬浮提示是禁用行唯一能自我解释的
        // 地方；没有理由的灰框会被读成"应用不让我做这个决定"。
        skipHooksReset: '重置只做获取与移动分支，不会触发这枚开关所辖的任何 hooks',
        flagsMergeOnly: '仅合并策略可用',
        // 参数用 `{{conflicts}}` 而不是 `{{count}}`：`lib/pullReport.tsx` 是这句唯一的
        // 生产者，它按数字数的是什么来命名；而 :388 那句会在同一句里放第二个数。`count`
        // 还会被 i18next 当成复数驱动变量，而这个 key 并不用复数。
        pullConflicts: '更新完成，{{conflicts}} 个文件存在冲突。请先解决冲突再提交。',
        pullDone: '更新完成',
        // 与 en-US 同一取舍：这是唯一不能以「更新完成」开头的入站句子。「提交前先检查」让
        // 这次运行停在合并提交之前——ref 没动、文件留在暂存区，而顶部的冲突横幅正在显示
        // 「合并进行中」。一句「更新完成」会和它当场互相打脸。带数与不带数各一条，因为
        // i18next 在 `count` 缺失时会回落到 `_other`，「个文件待检查」前面没有数字就是
        // `lib/pullReport.tsx` 一直拒绝打印的那种假零；无数那条不是死代码，gix 读车道没有
        // commit→commit 的差量，无提交的合并完全可能带着空测量回来。
        pullPending_one: '合并结果已留在暂存区，{{count}} 个文件待你检查后提交。',
        pullPending_other: '合并结果已留在暂存区，{{count}} 个文件待你检查后提交。',
        pullPending: '合并结果已留在暂存区，等你检查后提交。',
        // 自动合并统计（DESIGN.md 2.10.1/:388）。三句而非"一句带可选半句"，因为规范那两行
        // 声明的东西不同：无冲突只报一个数并给出列表，部分冲突要把两个数写在同一句里
        // （`lib/pullReport.tsx` 负责在两者间选择，且绝不打印它撑不住的零）。中文沿用
        // `pullConflicts` 已有的「更新完成，」开头——同一件事在同一个位置就该是同一个句式。
        pullAutoMerged_one: '更新完成，已自动合并 {{count}} 个文件',
        pullAutoMerged_other: '更新完成，已自动合并 {{count}} 个文件',
        pullAutoAndConflicts: '更新完成，自动合并 {{merged}} 个，冲突 {{conflicts}} 个。请先解决冲突再提交。',
        // :387 把按钮写成 [查看]，这里就只用两个字，让它跟在数字后面而不是另起一句。
        // `stash.view` 用「查看文件」是因为那一行没有别的主语——这里的 Toast 已经说过文件。
        pullViewMerged: '查看',
        // 「查看」打开的清单。只读（2.12.7）：合并已经结束、文件也已入暂存区，下一步归
        // 变更列表管。
        pullMerged: {
          title: '已自动合并的文件',
          intro: '这些文件来自远程，与你的本地改动合并成功，不需要你做决定。',
          pathsLabel_one: '已自动合并 {{count}} 个文件',
          pathsLabel_other: '已自动合并 {{count}} 个文件',
          morePaths_one: '另有 {{count}} 个文件',
          morePaths_other: '另有 {{count}} 个文件',
          stagedHint: '它们已经放入暂存区；可在变更列表里提交，也可以把其中任意文件移出暂存。',
          done: '完成',
        },
        fetchFailedRemotes: '失败：{{names}}',
        fetchUnreachedRemotes: '未联系：{{names}}',
        // 更新项目对话框在策略单选之外的文案（DESIGN.md 2.9.7「是否 stash 本地
        // 变更 / 是否清理已删除分支」）。标题与执行按钮复用 `updateTitle` 和
        // `shell.update`；策略标签复用上方的 `strategy*`——入站方式与拉取对话框
        // 是同一个选择。扁平的 `update*` 命名同时也避开了引擎的
        // `sync.update.<snake_case>` 错误键（遮蔽规则）。
        updateStashChanges: '先暂存本地变更',
        updateStashChangesDesc: '更新前把未提交的改动放到一边，更新完成后再放回来',
        // 同 en-US：will_stash 为假只发生在没有未提交改动时，说的是仓库而不是应用。仍要说出来：
        // 一个没有理由的灰色勾选框会被读成"应用不让我这么做"。
        updateStashNothing: '没有需要放置的未提交改动',
        // 数字来自预检结果而非对话框打开时的变更树——`UpdatePreviewDto` 从同一次
        // 快照读取两个数，保证与变更树显示的一致。
        updateStashTracked_one: '将放置 {{count}} 个已跟踪文件',
        updateStashTracked_other: '将放置 {{count}} 个已跟踪文件',
        updateStashUntracked_one: '{{count}} 个未跟踪文件保持原位',
        updateStashUntracked_other: '{{count}} 个未跟踪文件保持原位',
        // 同 en-US：没被放置的未跟踪文件仍是入站分支可以占据的路径，所以它会在
        // stash 参与之前就把更新挡住。这里先说明，下一次拒绝（sync.update.pull_failed
        // 里带出的路径）才不是谜，而是用户已经读到过的事。
        updateStashUntrackedNote: '未跟踪文件不会被放置，因此若入站分支新增了同名文件，仍可能让更新无法进行',
        updateCleanDeleted: '清理已删除分支',
        updateCleanDeletedDesc: '移除远程分支已被删除的本地分支',
        // 勾选后也不会动的候选行保留展示，让列表解释自己的缺口。sync.update.*
        // 引擎键是运行后的报告；这里是运行前的行内标注。
        updateCleanRowProtected: '受保护分支——保留',
        updateCleanRowCurrent: '当前检出的分支——保留',
        // 「这个列表比答案短」时的溢出提示。两个来源共用一句：预检对候选列表有上限
        // （MAX_CLEANUP_CANDIDATES，真实条数由 `candidate_total` 带出），结果报告也只逐行
        // 点名有限条跳过项（lib/updateReport.tsx 的 UPDATE_REPORT_MAX_ROWS）。都是"等 N 个"，
        // 所以共用一个键，免得两份措辞各自漂移。
        updateCleanMore_one: '等 {{count}} 个',
        updateCleanMore_other: '等 {{count}} 个',
        updateCleanEmpty: '没有本地分支的远程分支已被删除',
        // sync.update.prune_unavailable 的对话框侧对应：那句解释的是报告，
        // 这里提醒当前列表可能不完整——无法向 Git 查询哪些引用已过期。
        updateCleanPruneWarning: '无法向 Git 查询哪些远程跟踪引用已过期，此列表可能不完整',
        // 同 en-US：这两个附加勾选框背后的读取失败了。拉取本身仍可执行，所以这句只说明缺口，
        // 不拒绝整个对话框；引擎自己的那句话作为原因显示在它上面。
        updatePreviewUnavailable: '无法读取更新预检结果，这两个选项暂不可用',
        // 结果摘要：清理报告的每个数字一句话。
        updateResultDeleted_one: '已删除 {{count}} 个分支',
        updateResultDeleted_other: '已删除 {{count}} 个分支',
        updateResultPruned_one: '已清理 {{count}} 个远程跟踪引用',
        updateResultPruned_other: '已清理 {{count}} 个远程跟踪引用',
        updateResultSkipped_one: '已跳过 {{count}} 个分支',
        updateResultSkipped_other: '已跳过 {{count}} 个分支',
        // 同 en-US：跳过的行自己报名字，原因用引擎的 `sync.update.skip_*`。
        updateResultSkipRow: '{{branch}} —— 已保留：{{reason}}',
        updateResultSkipBare: '{{branch}} —— 已保留',
        // 同 en-US：这些分支是在本次清理的 prune 阶段才变得符合条件的，所以删除数
        // 可能大于用户看到的列表——不解释就像 bug。措辞是"不在上面的列表里"，
        // 不是"已删除"：新符合条件的分支同样可能出现在跳过行里。
        updateResultNewlyGone: '{{names}} 是本次清理远程引用后才符合条件的，因此不在上面的列表中',
        pushTitle: '推送',
        pushUpToHere: '推送至此提交',
        pushPreview: '将推送的提交',
        pushPreviewEmpty: '没有需要推送的提交',
        pushPreviewMore_one: '仅列出最新的 {{count}} 个提交',
        pushPreviewMore_other: '仅列出最新的 {{count}} 个提交',
        pushPreviewForeignMark: '由 {{name}} 撰写，不是你',
        pushPreviewForeignLegend: '* 由他人撰写的提交',
        branchLabel: '分支',
        remoteLabel: '远程',
        noRemotes: '尚未配置远程仓库',
        configureRemote: '配置远程…',
        pushFlags: '推送选项',
        setUpstream: '设置上游',
        setUpstreamDesc: '将该远程分支记录为本地的上游',
        forceWithLease: '带租约强制推送',
        forceWithLeaseDesc: '风险：会改写远程分支，但远端已被他人更新时会中止',
        tagsLabel: '推送标签',
        tagsNone: '不推送',
        tagsAll: '全部',
        tagsCurrent: '当前分支',
        pushDone: '已推送 {{branch}}',
        pushNoUpstream: '未配置上游分支。请执行：{{command}}',
        pushRejectedTitle: '推送被拒绝',
        pushRejectedBody: '远程仓库有你尚未获取的提交。请先更新分支，然后再次推送。',
        pushRejectedRebase: '获取并变基后推送',
        pushRejectedMerge: '获取并合并后推送',
        pushRejectedForce: '带租约强制推送',
        pushRejectedApply: '更新并推送',
        forceNotEnabled: '推送选项未启用',
        pushRejectedRemember: '记住此选择',
        pushRejectedRememberGlobal: '将其作为未单独设置更新的仓库的更新策略',
        pushRejectedRememberRepo: '该仓库已单独设置更新策略，因此仅更改该仓库',
        pushRejectedRememberNoForce: '改写远程分支仍按每次推送单独决定',
        pushRejectedRememberGroup: '可保留的选择',
        pushRejectedAutoUpdate: '下次自动更新并重试',
        pushRejectedAutoUpdateGlobal: '对未单独设置的仓库不再询问',
        pushRejectedAutoUpdateRepo: '该仓库已单独设置，因此仅更改该仓库',
        pushAutoUpdating: '远程有更新的提交——正在按{{strategy}}更新并再次推送',
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const sync_zhTW = {
  updateTitle: "更新專案",
  updateMenu: "更新（拉取）…",
  pushMenu: "推送…",
  target: "目標",
  noUpstreamHint: "未配置上游，使用當前分支",
  strategyMerge: "合併",
  strategyRebase: "變基",
  strategyReset: "重置",
  updateOptions: "更新選項",
  ffOnly: "僅快進",
  ffOnlyDesc: "無法快進時直接失敗，不生成合並提交",
  noFf: "禁止快進",
  noFfDesc: "始終生成合並提交",
  squash: "壓縮",
  squashDesc: "只應用改動，不記錄合併",
  noCommit: "提交前先檢查",
  noCommitDesc: "合併結果留在暫存區，合併提交由你建立",
  skipHooks: "跳過 Git hooks",
  skipHooksDesc: "本次更新不執行倉庫自身的任何 hooks：合併時的 pre-merge-commit、prepare-commit-msg、commit-msg、post-merge，以及變基逐提交重放觸發的那些，全部跳過",
  skipHooksReset: "重置只做獲取與移動分支，不會觸發這枚開關所轄的任何 hooks",
  flagsMergeOnly: "僅合併策略可用",
  pullConflicts: "更新完成，{{conflicts}} 個檔案存在衝突。請先解決衝突再提交。",
  pullDone: "更新完成",
  pullPending_other: "合併結果已留在暫存區，{{count}} 個檔案待你檢查後提交。",
  pullPending: "合併結果已留在暫存區，等你檢查後提交。",
  pullAutoMerged_other: "更新完成，已自動合併 {{count}} 個檔案",
  pullAutoAndConflicts: "更新完成，自動合併 {{merged}} 個，衝突 {{conflicts}} 個。請先解決衝突再提交。",
  pullViewMerged: "檢視",
  pullMerged: {
    title: "已自動合併的檔案",
    intro: "這些檔案來自遠端，與你的本地改動合併成功，不需要你做決定。",
    pathsLabel_other: "已自動合併 {{count}} 個檔案",
    morePaths_other: "另有 {{count}} 個檔案",
    stagedHint: "它們已經放入暫存區；可在變更列表裡提交，也可以把其中任意檔案移出暫存。",
    done: "完成",
  },
  fetchFailedRemotes: "失敗：{{names}}",
  fetchUnreachedRemotes: "未聯絡：{{names}}",
  updateStashChanges: "先暫存本地變更",
  updateStashChangesDesc: "更新前把未提交的改動放到一邊，更新完成後再放回來",
  updateStashNothing: "沒有需要放置的未提交改動",
  updateStashTracked_other: "將放置 {{count}} 個已跟蹤檔案",
  updateStashUntracked_other: "{{count}} 個未跟蹤檔案保持原位",
  updateStashUntrackedNote: "未跟蹤檔案不會被放置，因此若入站分支新增了同名檔案，仍可能讓更新無法進行",
  updateCleanDeleted: "清理已刪除分支",
  updateCleanDeletedDesc: "移除遠端分支已被刪除的本地分支",
  updateCleanRowProtected: "受保護分支——保留",
  updateCleanRowCurrent: "當前檢出的分支——保留",
  updateCleanMore_other: "等 {{count}} 個",
  updateCleanEmpty: "沒有本地分支的遠端分支已被刪除",
  updateCleanPruneWarning: "無法向 Git 查詢哪些遠端跟蹤引用已過期，此列表可能不完整",
  updatePreviewUnavailable: "無法讀取更新預檢結果，這兩個選項暫不可用",
  updateResultDeleted_other: "已刪除 {{count}} 個分支",
  updateResultPruned_other: "已清理 {{count}} 個遠端跟蹤引用",
  updateResultSkipped_other: "已跳過 {{count}} 個分支",
  updateResultSkipRow: "{{branch}} —— 已保留：{{reason}}",
  updateResultSkipBare: "{{branch}} —— 已保留",
  updateResultNewlyGone: "{{names}} 是本次清理遠端引用後才符合條件的，因此不在上面的列表中",
  pushTitle: "推送",
  pushUpToHere: "推送至此提交",
  pushPreview: "將推送的提交",
  pushPreviewEmpty: "沒有需要推送的提交",
  pushPreviewMore_other: "僅列出最新的 {{count}} 個提交",
  pushPreviewForeignMark: "由 {{name}} 撰寫，不是你",
  pushPreviewForeignLegend: "* 由他人撰寫的提交",
  branchLabel: "分支",
  remoteLabel: "遠端",
  noRemotes: "尚未配置遠端倉庫",
  configureRemote: "配置遠端…",
  pushFlags: "推送選項",
  setUpstream: "設定上游",
  setUpstreamDesc: "將該遠端分支記錄為本地的上游",
  forceWithLease: "帶租約強制推送",
  forceWithLeaseDesc: "風險：會改寫遠端分支，但遠端已被他人更新時會中止",
  tagsLabel: "推送標籤",
  tagsNone: "不推送",
  tagsAll: "全部",
  tagsCurrent: "當前分支",
  pushDone: "已推送 {{branch}}",
  pushNoUpstream: "未配置上游分支。請執行：{{command}}",
  pushRejectedTitle: "推送被拒絕",
  pushRejectedBody: "遠端倉庫有你尚未獲取的提交。請先更新分支，然後再次推送。",
  pushRejectedRebase: "獲取並變基後推送",
  pushRejectedMerge: "獲取併合並後推送",
  pushRejectedForce: "帶租約強制推送",
  pushRejectedApply: "更新並推送",
  forceNotEnabled: "推送選項未啟用",
  pushRejectedRemember: "記住此選擇",
  pushRejectedRememberGlobal: "將其作為未單獨設定更新的倉庫的更新策略",
  pushRejectedRememberRepo: "該倉庫已單獨設定更新策略，因此僅更改該倉庫",
  pushRejectedRememberNoForce: "改寫遠端分支仍按每次推送單獨決定",
  pushAutoUpdating: "遠端有更新的提交——正在按{{strategy}}更新並再次推送",
  pushRejectedRememberGroup: "可保留的選擇",
  pushRejectedAutoUpdate: "下次自動更新並重試",
  pushRejectedAutoUpdateGlobal: "對未單獨設定的倉庫不再詢問",
  pushRejectedAutoUpdateRepo: "該倉庫已單獨設定，因此僅更改該倉庫",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const sync_jaJP = {
  updateTitle: "プロジェクト更新",
  updateMenu: "更新（プル）…",
  pushMenu: "プッシュ…",
  target: "対象",
  noUpstreamHint: "上流が未設定のため、現在のブランチを使います",
  strategyMerge: "マージ",
  strategyRebase: "リベース",
  strategyReset: "リセット",
  updateOptions: "更新オプション",
  ffOnly: "ファストフォワードのみ",
  ffOnlyDesc: "マージコミットを作るくらいなら失敗させます",
  noFf: "ファストフォワード禁止",
  noFfDesc: "必ずマージコミットを作成します",
  squash: "スクワッシュ",
  squashDesc: "マージを記録せずに変更を適用します",
  noCommit: "コミット前に確認",
  noCommitDesc: "マージ結果はステージしたままにし、マージコミットはご自身で作成します",
  skipHooks: "Git Hooks をスキップ",
  skipHooksDesc: "この更新ではリポジトリ自身の Hooks は 1 つも実行されません: マージ時の pre-merge-commit、prepare-commit-msg、commit-msg、post-merge、およびリベースがコミットごとに発火させる Hooks のすべて",
  skipHooksReset: "リセットはフェッチとブランチの移動のみを行うため、このスイッチが制御する Hooks は実行されません",
  flagsMergeOnly: "マージ専用のオプション",
  pullConflicts: "更新は {{conflicts}} 個の競合ファイルを残して完了しました。コミット前に解決してください。",
  pullDone: "更新が完了しました",
  pullPending_other: "マージ結果はステージ済みのまま残っています。コミット前に {{count}} 個のファイルを確認してください。",
  pullPending: "マージ結果はステージ済みのまま、確認とコミットを待っています。",
  pullAutoMerged_other: "更新が完了し、{{count}} 個のファイルを自動マージしました",
  pullAutoAndConflicts: "更新が完了し、{{merged}} 個を自動マージ、{{conflicts}} 個が競合しました。コミット前に競合を解決してください。",
  pullViewMerged: "表示",
  pullMerged: {
    title: "自動マージされたファイル",
    intro: "これらのファイルはリモートから取り込まれ、判断を求められずにあなたの作業とマージされました。",
    pathsLabel_other: "{{count}} 個のファイルを自動マージしました",
    morePaths_other: "ほか {{count}} 個のファイル",
    stagedHint: "すでにステージされています。変更一覧でコミットするか、いつでもステージから外せます。",
    done: "完了",
  },
  fetchFailedRemotes: "失敗: {{names}}",
  fetchUnreachedRemotes: "接続未実施: {{names}}",
  updateStashChanges: "ローカルの変更をスタッシュ",
  updateStashChangesDesc: "更新のために未コミットの変更を退避し、終了後に戻します",
  updateStashNothing: "退避できる未コミットの変更がありません",
  updateStashTracked_other: "{{count}} 個の追跡ファイルを退避します",
  updateStashUntracked_other: "{{count}} 個の未追跡ファイルはそのままです",
  updateStashUntrackedNote: "未追跡ファイルは退避しないため、それらのいずれかを追加する入力側のブランチが、依然として更新を妨げることがあります",
  updateCleanDeleted: "削除されたブランチを整理",
  updateCleanDeletedDesc: "リモートブランチが削除されたローカルブランチを削除します",
  updateCleanRowProtected: "保護されたブランチ——保持",
  updateCleanRowCurrent: "現在チェックアウト中——保持",
  updateCleanMore_other: "ほか {{count}} 個",
  updateCleanEmpty: "リモートブランチが削除されたローカルブランチはありません",
  updateCleanPruneWarning: "どのリモート追跡 ref が古くなっているかを git に問い合わせできなかったため、この一覧は不完全な可能性があります",
  updatePreviewUnavailable: "更新プレビューを読み込めなかったため、これらのオプションは利用できません",
  updateResultDeleted_other: "{{count}} 個のブランチを削除しました",
  updateResultPruned_other: "{{count}} 個のリモート追跡 ref をプルーニングしました",
  updateResultSkipped_other: "{{count}} 個のブランチをスキップしました",
  updateResultSkipRow: "{{branch}} —— 保持: {{reason}}",
  updateResultSkipBare: "{{branch}} —— 保持",
  updateResultNewlyGone: "{{names}} は今回の実行がプルーニングを行って初めて条件に該当したため、上の一覧には含まれていません",
  pushTitle: "プッシュ",
  pushUpToHere: "ここまでをプッシュ",
  pushPreview: "プッシュするコミット",
  pushPreviewEmpty: "プッシュするものはありません",
  pushPreviewMore_other: "最新の {{count}} 件のコミットのみ表示しています",
  pushPreviewForeignMark: "{{name}} によるコミット（あなた以外）",
  pushPreviewForeignLegend: "* あなた以外が作成したコミット",
  branchLabel: "ブランチ",
  remoteLabel: "リモート",
  noRemotes: "リモートが設定されていません",
  configureRemote: "リモートを設定…",
  pushFlags: "プッシュオプション",
  setUpstream: "上流を設定",
  setUpstreamDesc: "そのリモートブランチを上流として記憶します",
  forceWithLease: "--force-with-lease で強制",
  forceWithLeaseDesc: "リスク: リモートブランチを書き換えますが、その間に動いていれば中止します",
  tagsLabel: "タグをプッシュ",
  tagsNone: "なし",
  tagsAll: "すべて",
  tagsCurrent: "現在のブランチ",
  pushDone: "{{branch}} をプッシュしました",
  pushNoUpstream: "上流が未設定です。実行: {{command}}",
  pushRejectedTitle: "プッシュが拒否されました",
  pushRejectedBody: "リモートにまだ取得していないコミットがあります。ブランチを更新してから再度プッシュしてください。",
  pushRejectedRebase: "フェッチしてリベースし、プッシュ",
  pushRejectedMerge: "フェッチしてマージし、プッシュ",
  pushRejectedForce: "--force-with-lease で強制",
  pushRejectedApply: "更新してプッシュ",
  forceNotEnabled: "プッシュオプションで有効になっていません",
  pushRejectedRemember: "この選択を記憶",
  pushRejectedRememberGlobal: "個別設定のないリポジトリの更新戦略として使用します",
  pushRejectedRememberRepo: "このリポジトリには独自の更新戦略があるため、その分だけ変更します",
  pushRejectedRememberNoForce: "リモートブランチの書き換えはプッシュごとの判断のままです",
  pushAutoUpdating: "リモートに新しいコミットがあります——{{strategy}} で更新して再プッシュしています",
  pushRejectedRememberGroup: "保持する選択",
  pushRejectedAutoUpdate: "次回は自動的に更新して再試行",
  pushRejectedAutoUpdateGlobal: "個別設定のないリポジトリでは今後確認しません",
  pushRejectedAutoUpdateRepo: "このリポジトリには個別の設定があるため、その分だけ変更します",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const sync_koKR = {
  updateTitle: "프로젝트 업데이트",
  updateMenu: "업데이트(풀)…",
  pushMenu: "푸시…",
  target: "대상",
  noUpstreamHint: "업스트림이 구성되지 않아 현재 브랜치를 사용합니다",
  strategyMerge: "병합",
  strategyRebase: "리베이스",
  strategyReset: "재설정",
  updateOptions: "업데이트 옵션",
  ffOnly: "패스트포워드만",
  ffOnlyDesc: "병합 커밋을 만들지 않고 실패로 처리",
  noFf: "패스트포워드 금지",
  noFfDesc: "항상 병합 커밋을 생성",
  squash: "스쿼시",
  squashDesc: "병합을 기록하지 않고 변경만 적용",
  noCommit: "커밋 전에 검토",
  noCommitDesc: "병합된 파일을 스테이징된 상태로 두고, 병합 커밋은 직접 만듭니다",
  skipHooks: "Git hook 건너뛰기",
  skipHooksDesc: "이 업데이트에서는 저장소 자체의 hook이 실행되지 않습니다: 병합 시의 pre-merge-commit, prepare-commit-msg, commit-msg, post-merge와 리베이스가 커밋마다 실행하는 hook 모두 건너뜁니다",
  skipHooksReset: "재설정은 페치와 브랜치 이동만 하며, 이 스위치가 다루는 hook을 하나도 실행하지 않습니다",
  flagsMergeOnly: "병합 전용 옵션",
  pullConflicts: "업데이트가 충돌 파일 {{conflicts}}개로 완료되었습니다. 커밋 전에 충돌을 해결하십시오.",
  pullDone: "업데이트 완료",
  pullPending_other: "병합 결과가 스테이징된 채로 남았습니다. 커밋 전 {{count}}개 파일을 검토하십시오.",
  pullPending: "병합 결과가 스테이징된 채로 남아 검토와 커밋을 기다립니다.",
  pullAutoMerged_other: "업데이트 완료, 파일 {{count}}개 자동 병합됨",
  pullAutoAndConflicts: "업데이트 완료, {{merged}}개 자동 병합, {{conflicts}}개 충돌. 커밋 전에 충돌을 해결하십시오.",
  pullViewMerged: "보기",
  pullMerged: {
    title: "자동 병합된 파일",
    intro: "이 파일들은 원격에서 들어와 현지 작업과 결정 없이 병합되었습니다.",
    pathsLabel_other: "파일 {{count}}개 자동 병합됨",
    morePaths_other: "외 {{count}}개 파일",
    stagedHint: "이미 스테이징되어 있습니다. 변경 목록에서 커밋하거나 아무 파일이나 다시 스테이징 해제할 수 있습니다.",
    done: "완료",
  },
  fetchFailedRemotes: "실패: {{names}}",
  fetchUnreachedRemotes: "연결하지 않음: {{names}}",
  updateStashChanges: "로컬 변경 스태시",
  updateStashChangesDesc: "업데이트 동안 미커밋 변경을 따로 보관했다가 나중에 되돌립니다",
  updateStashNothing: "따로 보관할 미커밋 변경이 없습니다",
  updateStashTracked_other: "추적 파일 {{count}}개를 따로 보관합니다",
  updateStashUntracked_other: "추적되지 않은 파일 {{count}}개는 제자리에 있습니다",
  updateStashUntrackedNote: "추적되지 않은 파일은 따로 보관하지 않으므로, 그런 파일을 새로 추가하는 유입 브랜치가 업데이트를 막을 수 있습니다",
  updateCleanDeleted: "삭제된 브랜치 정리",
  updateCleanDeletedDesc: "원격 브랜치가 삭제된 로컬 브랜치를 제거합니다",
  updateCleanRowProtected: "보호된 브랜치 — 유지",
  updateCleanRowCurrent: "현재 체크아웃됨 — 유지",
  updateCleanMore_other: "외 {{count}}개",
  updateCleanEmpty: "원격 브랜치가 삭제된 로컬 브랜치가 없습니다",
  updateCleanPruneWarning: "어느 원격 추적 ref가 오래됐는지 Git에 물어볼 수 없어 이 목록이 불완전할 수 있습니다",
  updatePreviewUnavailable: "업데이트 미리보기를 읽을 수 없어 이 옵션들을 사용할 수 없습니다",
  updateResultDeleted_other: "브랜치 {{count}}개 삭제됨",
  updateResultPruned_other: "원격 추적 ref {{count}}개 정리됨",
  updateResultSkipped_other: "브랜치 {{count}}개 건너뜀",
  updateResultSkipRow: "{{branch}} — 유지: {{reason}}",
  updateResultSkipBare: "{{branch}} — 유지",
  updateResultNewlyGone: "{{names}}는 이번 실행에서 원격 ref를 정리한 뒤에야 대상이 되었으므로 위 목록에 없었습니다",
  pushTitle: "푸시",
  pushUpToHere: "여기까지 모두 푸시",
  pushPreview: "푸시할 커밋",
  pushPreviewEmpty: "푸시할 항목 없음",
  pushPreviewMore_other: "최신 커밋 {{count}}개만 표시됩니다",
  pushPreviewForeignMark: "{{name}} 작성, 본인이 아님",
  pushPreviewForeignLegend: "* 다른 사람이 작성한 커밋",
  branchLabel: "브랜치",
  remoteLabel: "원격",
  noRemotes: "구성된 원격이 없습니다",
  configureRemote: "원격 구성…",
  pushFlags: "푸시 옵션",
  setUpstream: "업스트림 설정",
  setUpstreamDesc: "이 원격 브랜치를 업스트림으로 기억합니다",
  forceWithLease: "리스와 함께 강제",
  forceWithLeaseDesc: "위험: 원격 브랜치를 다시 쓰지만, 그 사이에 원격이 움직였으면 중단합니다",
  tagsLabel: "태그 푸시",
  tagsNone: "안 함",
  tagsAll: "전체",
  tagsCurrent: "현재 브랜치",
  pushDone: "{{branch}} 푸시 완료",
  pushNoUpstream: "업스트림이 구성되지 않았습니다. 실행: {{command}}",
  pushRejectedTitle: "푸시 거부됨",
  pushRejectedBody: "원격에 아직 가져오지 않은 커밋이 있습니다. 브랜치를 업데이트한 뒤 다시 푸시하십시오.",
  pushRejectedRebase: "페치 후 리베이스하고 푸시",
  pushRejectedMerge: "페치 후 병합하고 푸시",
  pushRejectedForce: "리스와 함께 강제",
  pushRejectedApply: "업데이트 후 푸시",
  forceNotEnabled: "푸시 옵션에서 활성화되지 않음",
  pushRejectedRemember: "이 선택 기억",
  pushRejectedRememberGlobal: "자체 설정이 없는 저장소의 업데이트 전략으로 사용합니다",
  pushRejectedRememberRepo: "이 저장소에는 자체 업데이트 전략이 있어 이 저장소만 변경됩니다",
  pushRejectedRememberNoForce: "원격 브랜치 다시 쓰기는 푸시 때마다 계속 결정합니다",
  pushAutoUpdating: "원격에 더 최신 커밋 있음 — {{strategy}}(으)로 업데이트 후 다시 푸시",
  pushRejectedRememberGroup: "유지할 선택",
  pushRejectedAutoUpdate: "다음에는 자동으로 업데이트 후 재시도",
  pushRejectedAutoUpdateGlobal: "자체 설정이 없는 저장소에 대해 더 묻지 않음",
  pushRejectedAutoUpdateRepo: "이 저장소에는 자체 설정이 있어 이 저장소만 변경됩니다",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const sync_deDE = {
  updateTitle: "Projekt aktualisieren",
  updateMenu: "Aktualisieren (Pull) …",
  pushMenu: "Pushen …",
  target: "Ziel",
  noUpstreamHint: "Kein Upstream konfiguriert; der aktuelle Branch wird verwendet",
  strategyMerge: "Mergen",
  strategyRebase: "Rebase",
  strategyReset: "Reset",
  updateOptions: "Update-Optionen",
  ffOnly: "Nur Fast-forward",
  ffOnlyDesc: "Fehlschlagen, statt einen Merge-Commit zu erstellen",
  noFf: "Kein Fast-forward",
  noFfDesc: "Immer einen Merge-Commit erstellen",
  squash: "Squash",
  squashDesc: "Änderungen anwenden, ohne eine Zusammenführung aufzuzeichnen",
  noCommit: "Vor dem Committen prüfen",
  noCommitDesc: "Die gemergten Dateien gestaged lassen; den Merge-Commit erstellen Sie",
  skipHooks: "Git-Hooks überspringen",
  skipHooksDesc: "Bei diesem Update läuft keiner der Hooks des Repositories selbst: weder pre-merge-commit, prepare-commit-msg, commit-msg oder post-merge beim Mergen, noch die Pro-Commit-Hooks, die ein Rebase auslöst",
  skipHooksReset: "„Reset“ holt nur und bewegt den Branch, wobei keiner der Hooks läuft, die diese Option steuert",
  flagsMergeOnly: "Nur-beim-Mergen-Optionen",
  pullConflicts: "Update mit {{conflicts}} konfliktbehafteten Datei(en) abgeschlossen. Lösen Sie sie, bevor Sie committen.",
  pullDone: "Update abgeschlossen",
  pullPending_one: "Merge hat {{count}} Datei zur Prüfung vor dem Committen im Staging-Bereich gelassen.",
  pullPending_other: "Merge hat {{count}} Dateien zur Prüfung vor dem Committen im Staging-Bereich gelassen.",
  pullPending: "Merge hat Dateien im Staging-Bereich gelassen, zur Prüfung und zum Committen durch Sie.",
  pullAutoMerged_one: "Update abgeschlossen, {{count}} Datei automatisch zusammengeführt",
  pullAutoMerged_other: "Update abgeschlossen, {{count}} Dateien automatisch zusammengeführt",
  pullAutoAndConflicts: "Update abgeschlossen, {{merged}} automatisch zusammengeführt, {{conflicts}} mit Konflikten. Lösen Sie die Konflikte, bevor Sie committen.",
  pullViewMerged: "Anzeigen",
  pullMerged: {
    title: "Automatisch zusammengeführte Dateien",
    intro: "Diese Dateien kamen vom Remote herein und wurden ohne Entscheidungsbedarf mit Ihrer Arbeit zusammengeführt.",
    pathsLabel_one: "{{count}} Datei automatisch zusammengeführt",
    pathsLabel_other: "{{count}} Dateien automatisch zusammengeführt",
    morePaths_one: "und {{count}} weitere Datei",
    morePaths_other: "und {{count}} weitere Dateien",
    stagedHint: "Sie sind bereits gestaged; in der Änderungsliste können Sie sie committen oder einzelne wieder herausnehmen.",
    done: "Fertig",
  },
  fetchFailedRemotes: "Fehlgeschlagen: {{names}}",
  fetchUnreachedRemotes: "Nicht kontaktiert: {{names}}",
  updateStashChanges: "Lokale Änderungen stashen",
  updateStashChangesDesc: "Ihre nicht committeten Änderungen für das Update beiseitelegen und danach zurücksetzen",
  updateStashNothing: "Es gibt keine nicht committeten Änderungen, die beiseitegelegt werden könnten",
  updateStashTracked_one: "{{count}} verfolgte Datei wird beiseitegelegt",
  updateStashTracked_other: "{{count}} verfolgte Dateien werden beiseitegelegt",
  updateStashUntracked_one: "{{count}} unverfolgte Datei bleibt, wo sie ist",
  updateStashUntracked_other: "{{count}} unverfolgte Dateien bleiben, wo sie sind",
  updateStashUntrackedNote: "Unverfolgte Dateien werden nicht beiseitegelegt, daher kann ein eingehender Branch, der eine davon hinzufügt, das Update weiterhin stoppen",
  updateCleanDeleted: "Gelöschte Branches aufräumen",
  updateCleanDeletedDesc: "Lokale Branches entfernen, deren Remote-Branch gelöscht wurde",
  updateCleanRowProtected: "Geschützter Branch – behalten",
  updateCleanRowCurrent: "Aktuell ausgecheckt – behalten",
  updateCleanMore_one: "und {{count}} weitere",
  updateCleanMore_other: "und {{count}} weitere",
  updateCleanEmpty: "Kein lokaler Branch hat einen gelöschten Remote-Branch",
  updateCleanPruneWarning: "Git konnte nicht gefragt werden, welche Remote-Tracking-Refs veraltet sind, daher ist diese Liste möglicherweise unvollständig",
  updatePreviewUnavailable: "Die Update-Vorschau konnte nicht gelesen werden, daher sind diese Optionen nicht verfügbar",
  updateResultDeleted_one: "{{count}} Branch gelöscht",
  updateResultDeleted_other: "{{count}} Branches gelöscht",
  updateResultPruned_one: "{{count}} Remote-Tracking-Ref bereinigt",
  updateResultPruned_other: "{{count}} Remote-Tracking-Refs bereinigt",
  updateResultSkipped_one: "{{count}} Branch übersprungen",
  updateResultSkipped_other: "{{count}} Branches übersprungen",
  updateResultSkipRow: "{{branch}} – behalten: {{reason}}",
  updateResultSkipBare: "{{branch}} – behalten",
  updateResultNewlyGone: "{{names}} wurden erst durch das Bereinigen in diesem Lauf geeignet, daher waren sie nicht in der obigen Liste",
  pushTitle: "Pushen",
  pushUpToHere: "Alles bis hierher pushen",
  pushPreview: "Zu pushende Commits",
  pushPreviewEmpty: "Nichts zu pushen",
  pushPreviewMore_one: "Nur der neueste {{count}} Commit ist aufgelistet",
  pushPreviewMore_other: "Nur die neuesten {{count}} Commits sind aufgelistet",
  pushPreviewForeignMark: "Von {{name}} verfasst, nicht von Ihnen",
  pushPreviewForeignLegend: "* Von jemand anderem verfasst",
  branchLabel: "Branch",
  remoteLabel: "Remote",
  noRemotes: "Keine Remotes konfiguriert",
  configureRemote: "Remote konfigurieren …",
  pushFlags: "Push-Optionen",
  setUpstream: "Upstream festlegen",
  setUpstreamDesc: "Den Remote-Branch als Upstream merken",
  forceWithLease: "Force with lease",
  forceWithLeaseDesc: "Risiko: überschreibt den Remote-Branch, bricht aber ab, wenn er sich inzwischen bewegt hat",
  tagsLabel: "Tags pushen",
  tagsNone: "Keine",
  tagsAll: "Alle",
  tagsCurrent: "Aktueller Branch",
  pushDone: "{{branch}} gepusht",
  pushNoUpstream: "Kein Upstream konfiguriert. Führen Sie aus: {{command}}",
  pushRejectedTitle: "Push abgelehnt",
  pushRejectedBody: "Das Remote hat Commits, die Sie noch nicht haben. Aktualisieren Sie den Branch und pushen Sie dann erneut.",
  pushRejectedRebase: "Fetchen und rebasen, dann pushen",
  pushRejectedMerge: "Fetchen und mergen, dann pushen",
  pushRejectedForce: "Force with lease",
  pushRejectedApply: "Aktualisieren und pushen",
  forceNotEnabled: "in den Push-Optionen nicht aktiviert",
  pushRejectedRemember: "Diese Wahl merken",
  pushRejectedRememberGlobal: "Als Update-Strategie für Repositories ohne eigene Einstellung verwenden",
  pushRejectedRememberRepo: "Dieses Repository hat eine eigene Update-Strategie, daher ändert sich nur diese",
  pushRejectedRememberNoForce: "Das Überschreiben des Remote-Branch bleibt eine Entscheidung pro Push",
  pushAutoUpdating: "Das Remote hat neuere Commits – Update mit {{strategy}} und erneutes Pushen",
  pushRejectedRememberGroup: "Zu behaltende Wahlen",
  pushRejectedAutoUpdate: "Beim nächsten Mal automatisch aktualisieren und erneut versuchen",
  pushRejectedAutoUpdateGlobal: "Bei Repositories ohne eigene Einstellung nicht weiter nachfragen",
  pushRejectedAutoUpdateRepo: "Dieses Repository hat eine eigene Einstellung, daher ändert sich nur diese",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const sync_frFR = {
  updateTitle: "Mettre à jour le projet",
  updateMenu: "Mettre à jour (Pull)…",
  pushMenu: "Pousser…",
  target: "Cible",
  noUpstreamHint: "Aucun upstream configuré ; la branche actuelle est utilisée",
  strategyMerge: "Fusion",
  strategyRebase: "Rebase",
  strategyReset: "Reset",
  updateOptions: "Options de mise à jour",
  ffOnly: "Fast-forward uniquement",
  ffOnlyDesc: "Échouer au lieu de créer un commit de fusion",
  noFf: "Pas de fast-forward",
  noFfDesc: "Toujours créer un commit de fusion",
  squash: "Squash",
  squashDesc: "Appliquer les modifications sans enregistrer de fusion",
  noCommit: "Vérifier avant de valider",
  noCommitDesc: "Laisser les fichiers fusionnés préparés ; c'est vous qui faites le commit de fusion",
  skipHooks: "Passer les hooks Git",
  skipHooksDesc: "Aucun hook propre au dépôt ne s'exécute pour cette mise à jour : ni pre-merge-commit, prepare-commit-msg, commit-msg ni post-merge lors d'une fusion, ni les hooks par commit qu'un rebase déclenche",
  skipHooksReset: "Reset ne fait que récupérer et déplacer la branche, sans exécuter aucun des hooks que cette option contrôle",
  flagsMergeOnly: "Options propres à la fusion",
  pullConflicts: "La mise à jour s'est terminée avec {{conflicts}} fichier(s) en conflit. Résolvez-les avant de valider.",
  pullDone: "Mise à jour terminée",
  pullPending_one: "Fusion laissée en préparation : {{count}} fichier à vérifier avant de valider.",
  pullPending_other: "Fusion laissée en préparation : {{count}} fichiers à vérifier avant de valider.",
  pullPending: "Fusion laissée en préparation, en attente de votre vérification et validation.",
  pullAutoMerged_one: "Mise à jour terminée, {{count}} fichier fusionné automatiquement",
  pullAutoMerged_other: "Mise à jour terminée, {{count}} fichiers fusionnés automatiquement",
  pullAutoAndConflicts: "Mise à jour terminée, {{merged}} fusionné(s) automatiquement, {{conflicts}} en conflit. Résolvez les conflits avant de valider.",
  pullViewMerged: "Afficher",
  pullMerged: {
    title: "Fichiers fusionnés automatiquement",
    intro: "Ces fichiers sont arrivés du remote et ont fusionné avec votre travail sans nécessiter de décision.",
    pathsLabel_one: "{{count}} fichier fusionné automatiquement",
    pathsLabel_other: "{{count}} fichiers fusionnés automatiquement",
    morePaths_one: "et {{count}} fichier de plus",
    morePaths_other: "et {{count}} fichiers de plus",
    stagedHint: "Ils sont déjà préparés ; la liste des modifications vous permet de les valider ou d'en retirer un.",
    done: "Terminé",
  },
  fetchFailedRemotes: "Échec : {{names}}",
  fetchUnreachedRemotes: "Non contactés : {{names}}",
  updateStashChanges: "Mettre les modifications locales en stash",
  updateStashChangesDesc: "Mettre de côté vos modifications non validées pour la mise à jour, puis les remettre ensuite",
  updateStashNothing: "Il n'y a aucune modification non validée à mettre de côté",
  updateStashTracked_one: "{{count}} fichier suivi sera mis de côté",
  updateStashTracked_other: "{{count}} fichiers suivis seront mis de côté",
  updateStashUntracked_one: "{{count}} fichier non suivi reste en place",
  updateStashUntracked_other: "{{count}} fichiers non suivis restent en place",
  updateStashUntrackedNote: "Les fichiers non suivis ne sont pas mis de côté ; une branche entrante qui en ajoute un peut donc encore arrêter la mise à jour",
  updateCleanDeleted: "Nettoyer les branches supprimées",
  updateCleanDeletedDesc: "Supprimer les branches locales dont la branche remote a été supprimée",
  updateCleanRowProtected: "Branche protégée — conservée",
  updateCleanRowCurrent: "Checkout actuel — conservée",
  updateCleanMore_one: "et {{count}} de plus",
  updateCleanMore_other: "et {{count}} de plus",
  updateCleanEmpty: "Aucune branche locale n'a de branche remote supprimée",
  updateCleanPruneWarning: "Git n'a pas pu être interrogé sur les refs remote-tracking périmées, cette liste peut donc être incomplète",
  updatePreviewUnavailable: "L'aperçu de la mise à jour n'a pas pu être lu, ces options sont donc indisponibles",
  updateResultDeleted_one: "{{count}} branche supprimée",
  updateResultDeleted_other: "{{count}} branches supprimées",
  updateResultPruned_one: "{{count}} ref remote-tracking purgée",
  updateResultPruned_other: "{{count}} refs remote-tracking purgées",
  updateResultSkipped_one: "{{count}} branche ignorée",
  updateResultSkipped_other: "{{count}} branches ignorées",
  updateResultSkipRow: "{{branch}} — conservée : {{reason}}",
  updateResultSkipBare: "{{branch}} — conservée",
  updateResultNewlyGone: "{{names}} ne sont devenus éligibles que lorsque cette exécution a purgé ; ils n'étaient donc pas dans la liste ci-dessus",
  pushTitle: "Pousser",
  pushUpToHere: "Pousser Tout jusqu'ici",
  pushPreview: "Commits à pousser",
  pushPreviewEmpty: "Rien à pousser",
  pushPreviewMore_one: "Seul le commit le plus récent (sur {{count}}) est listé",
  pushPreviewMore_other: "Seuls les {{count}} commits les plus récents sont listés",
  pushPreviewForeignMark: "Créé par {{name}}, pas par vous",
  pushPreviewForeignLegend: "* Créé par quelqu'un d'autre",
  branchLabel: "Branche",
  remoteLabel: "Remote",
  noRemotes: "Aucun remote configuré",
  configureRemote: "Configurer un remote…",
  pushFlags: "Options de poussée",
  setUpstream: "Définir l'upstream",
  setUpstreamDesc: "Mémoriser la branche remote comme upstream",
  forceWithLease: "Forcer avec lease",
  forceWithLeaseDesc: "Risque : réécrit la branche remote, mais abandonne si elle a bougé entre-temps",
  tagsLabel: "Pousser les tags",
  tagsNone: "Aucun",
  tagsAll: "Tous",
  tagsCurrent: "Branche actuelle",
  pushDone: "{{branch}} poussée",
  pushNoUpstream: "Aucun upstream configuré. Exécutez : {{command}}",
  pushRejectedTitle: "Poussée rejetée",
  pushRejectedBody: "Le remote a des commits que vous n'avez pas encore. Mettez à jour la branche, puis poussez de nouveau.",
  pushRejectedRebase: "Récupérer et rebaser, puis pousser",
  pushRejectedMerge: "Récupérer et fusionner, puis pousser",
  pushRejectedForce: "Forcer avec lease",
  pushRejectedApply: "Mettre à jour et pousser",
  forceNotEnabled: "non activé dans les options de poussée",
  pushRejectedRemember: "Mémoriser ce choix",
  pushRejectedRememberGlobal: "L'utiliser comme stratégie de mise à jour pour les dépôts sans réglage propre",
  pushRejectedRememberRepo: "Ce dépôt a sa propre stratégie de mise à jour, seul lui change donc",
  pushRejectedRememberNoForce: "Réécrire la branche remote reste une décision par poussée",
  pushAutoUpdating: "Le remote a des commits plus récents — mise à jour avec {{strategy}} puis nouvelle poussée",
  pushRejectedRememberGroup: "Choix à conserver",
  pushRejectedAutoUpdate: "Mettre à jour et réessayer automatiquement la prochaine fois",
  pushRejectedAutoUpdateGlobal: "Ne plus poser de question pour les dépôts sans réglage propre",
  pushRejectedAutoUpdateRepo: "Ce dépôt a son propre réglage, seul lui change donc",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const sync_esES = {
  updateTitle: "Actualizar proyecto",
  updateMenu: "Actualizar (Pull)…",
  pushMenu: "Enviar…",
  target: "Destino",
  noUpstreamHint: "No hay upstream configurado; se usa la rama actual",
  strategyMerge: "Fusionar",
  strategyRebase: "Rebase",
  strategyReset: "Reset",
  updateOptions: "Opciones de actualización",
  ffOnly: "Solo avance rápido",
  ffOnlyDesc: "Fallar en lugar de crear un commit de fusión",
  noFf: "Sin avance rápido",
  noFfDesc: "Crear siempre un commit de fusión",
  squash: "Squash",
  squashDesc: "Aplicar los cambios sin registrar una fusión",
  noCommit: "Revisar antes de confirmar",
  noCommitDesc: "Dejar los archivos fusionados preparados; usted hace el commit de fusión",
  skipHooks: "Omitir hooks de Git",
  skipHooksDesc: "Ningún hook propio del repositorio se ejecuta en esta actualización: ni pre-merge-commit, prepare-commit-msg, commit-msg ni post-merge en una fusión, ni los hooks por commit que dispara un rebase",
  skipHooksReset: "Reset solo extrae y mueve la rama, lo que no ejecuta ninguno de los hooks que controla este interruptor",
  flagsMergeOnly: "Opciones solo de fusión",
  pullConflicts: "La actualización terminó con {{conflicts}} archivo(s) en conflicto. Resuélvalos antes de confirmar.",
  pullDone: "Actualización completada",
  pullPending_one: "La fusión dejó preparado: {{count}} archivo que revisar antes de confirmar.",
  pullPending_other: "La fusión dejó preparado: {{count}} archivos que revisar antes de confirmar.",
  pullPending: "La fusión dejó cambios preparados, a la espera de que los revise y confirme.",
  pullAutoMerged_one: "Actualización completada; {{count}} archivo fusionado automáticamente",
  pullAutoMerged_other: "Actualización completada; {{count}} archivos fusionados automáticamente",
  pullAutoAndConflicts: "Actualización completada; {{merged}} fusionados automáticamente, {{conflicts}} en conflicto. Resuelva los conflictos antes de confirmar.",
  pullViewMerged: "Ver",
  pullMerged: {
    title: "Archivos fusionados automáticamente",
    intro: "Estos archivos llegaron del remoto y se fusionaron con su trabajo sin necesitar una decisión.",
    pathsLabel_one: "{{count}} archivo fusionado automáticamente",
    pathsLabel_other: "{{count}} archivos fusionados automáticamente",
    morePaths_one: "y {{count}} archivo más",
    morePaths_other: "y {{count}} archivos más",
    stagedHint: "Ya están preparados; la lista de cambios le permite confirmarlos o sacar cualquiera de ellos.",
    done: "Listo",
  },
  fetchFailedRemotes: "Fallidos: {{names}}",
  fetchUnreachedRemotes: "Sin contactar: {{names}}",
  updateStashChanges: "Guardar cambios locales en el stash",
  updateStashChangesDesc: "Aparcar sus cambios sin confirmar para la actualización y devolverlos después",
  updateStashNothing: "No hay cambios sin confirmar que aparcar",
  updateStashTracked_one: "Se aparcará {{count}} archivo con seguimiento",
  updateStashTracked_other: "Se aparcarán {{count}} archivos con seguimiento",
  updateStashUntracked_one: "{{count}} archivo sin seguimiento se queda donde está",
  updateStashUntracked_other: "{{count}} archivos sin seguimiento se quedan donde están",
  updateStashUntrackedNote: "Los archivos sin seguimiento no se aparcan, por lo que una rama entrante que añada uno de ellos aún puede detener la actualización",
  updateCleanDeleted: "Limpiar ramas eliminadas",
  updateCleanDeletedDesc: "Quitar ramas locales cuya rama remota se ha eliminado",
  updateCleanRowProtected: "Rama protegida — se conserva",
  updateCleanRowCurrent: "Activada actualmente — se conserva",
  updateCleanMore_one: "y {{count}} más",
  updateCleanMore_other: "y {{count}} más",
  updateCleanEmpty: "Ninguna rama local tiene una rama remota eliminada",
  updateCleanPruneWarning: "No se pudo preguntar a Git qué referencias de seguimiento remoto están obsoletas, por lo que esta lista puede estar incompleta",
  updatePreviewUnavailable: "No se pudo leer la vista previa de la actualización, por lo que estas opciones no están disponibles",
  updateResultDeleted_one: "{{count}} rama eliminada",
  updateResultDeleted_other: "{{count}} ramas eliminadas",
  updateResultPruned_one: "{{count}} referencia de seguimiento remoto purgada",
  updateResultPruned_other: "{{count}} referencias de seguimiento remoto purgadas",
  updateResultSkipped_one: "{{count}} rama omitida",
  updateResultSkipped_other: "{{count}} ramas omitidas",
  updateResultSkipRow: "{{branch}} — conservada: {{reason}}",
  updateResultSkipBare: "{{branch}} — conservada",
  updateResultNewlyGone: "{{names}} solo cumplieron los requisitos cuando esta ejecución purgó, por lo que no estaban en la lista de arriba",
  pushTitle: "Enviar",
  pushUpToHere: "Enviar todo hasta aquí",
  pushPreview: "Commits a enviar",
  pushPreviewEmpty: "Nada que enviar",
  pushPreviewMore_one: "Solo se muestra el commit más reciente ({{count}})",
  pushPreviewMore_other: "Solo se muestran los {{count}} commits más recientes",
  pushPreviewForeignMark: "Creado por {{name}}, no por usted",
  pushPreviewForeignLegend: "* Creado por otra persona",
  branchLabel: "Rama",
  remoteLabel: "Remoto",
  noRemotes: "No hay remotos configurados",
  configureRemote: "Configurar remoto…",
  pushFlags: "Opciones de envío",
  setUpstream: "Definir upstream",
  setUpstreamDesc: "Recordar la rama remota como upstream",
  forceWithLease: "Forzar con lease",
  forceWithLeaseDesc: "Riesgo: reescribe la rama remota, pero se aborta si esta se movió mientras tanto",
  tagsLabel: "Enviar etiquetas",
  tagsNone: "Ninguna",
  tagsAll: "Todas",
  tagsCurrent: "Rama actual",
  pushDone: "{{branch}} enviada",
  pushNoUpstream: "No hay upstream configurado. Ejecute: {{command}}",
  pushRejectedTitle: "Envío rechazado",
  pushRejectedBody: "El remoto tiene commits que usted aún no tiene. Actualice la rama y vuelva a enviar.",
  pushRejectedRebase: "Extraer y hacer rebase, luego enviar",
  pushRejectedMerge: "Extraer y fusionar, luego enviar",
  pushRejectedForce: "Forzar con lease",
  pushRejectedApply: "Actualizar y enviar",
  forceNotEnabled: "no activado en las opciones de envío",
  pushRejectedRemember: "Recordar esta elección",
  pushRejectedRememberGlobal: "Usarla como estrategia de actualización de los repositorios sin ajuste propio",
  pushRejectedRememberRepo: "Este repositorio tiene su propia estrategia de actualización, por lo que solo cambia ella",
  pushRejectedRememberNoForce: "Reescribir la rama remota seguirá siendo una decisión por envío",
  pushAutoUpdating: "El remoto tiene commits más recientes — actualizando con {{strategy}} y volviendo a enviar",
  pushRejectedRememberGroup: "Opciones que conservar",
  pushRejectedAutoUpdate: "Actualizar y reintentar automáticamente la próxima vez",
  pushRejectedAutoUpdateGlobal: "No hacer más preguntas en repositorios sin ajuste propio",
  pushRejectedAutoUpdateRepo: "Este repositorio tiene su propio ajuste, por lo que solo cambia él",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const sync_ruRU = {
  updateTitle: "Обновить проект",
  updateMenu: "Обновление (pull)…",
  pushMenu: "Отправка…",
  target: "Цель",
  noUpstreamHint: "Вышестоящая ветка не настроена; используется текущая ветка",
  strategyMerge: "Слияние",
  strategyRebase: "Перебаза",
  strategyReset: "Сброс",
  updateOptions: "Параметры обновления",
  ffOnly: "Только перемотка вперёд",
  ffOnlyDesc: "Завершиться ошибкой вместо создания коммита слияния",
  noFf: "Без перемотки вперёд",
  noFfDesc: "Всегда создавать коммит слияния",
  squash: "Объединить (squash)",
  squashDesc: "Применить изменения без записи слияния",
  noCommit: "Проверить перед коммитом",
  noCommitDesc: "Оставить слитые файлы в индексе; коммит слияния создаёте вы",
  skipHooks: "Пропустить Git hooks",
  skipHooksDesc: "При этом обновлении не выполняется ни один hook самого репозитория: ни pre-merge-commit, prepare-commit-msg, commit-msg или post-merge при слиянии, ни покоммитные hooks, которые запускает перебаза",
  skipHooksReset: "Сброс только выполняет получение и перемещает ветку, при этом не выполняется ни один hook, который контролирует этот переключатель",
  flagsMergeOnly: "Параметры только для слияния",
  pullConflicts: "Обновление завершено, конфликтных файлов: {{conflicts}}. Разрешите их перед коммитом.",
  pullDone: "Обновление завершено",
  pullPending_one: "Слияние оставило в индексе: файл для проверки перед коммитом — {{count}}.",
  pullPending_few: "Слияние оставило в индексе: файла для проверки перед коммитом — {{count}}.",
  pullPending_many: "Слияние оставило в индексе: файлов для проверки перед коммитом — {{count}}.",
  pullPending_other: "Слияние оставило в индексе: файлов для проверки перед коммитом — {{count}}.",
  pullPending: "Слияние оставило результат в индексе, ожидая вашей проверки и коммита.",
  pullAutoMerged_one: "Обновление завершено, автоматически слит {{count}} файл",
  pullAutoMerged_few: "Обновление завершено, автоматически слито {{count}} файла",
  pullAutoMerged_many: "Обновление завершено, автоматически слито {{count}} файлов",
  pullAutoMerged_other: "Обновление завершено, автоматически слито {{count}} файлов",
  pullAutoAndConflicts: "Обновление завершено: автоматически слито {{merged}}, конфликтов {{conflicts}}. Разрешите конфликты перед коммитом.",
  pullViewMerged: "Просмотр",
  pullMerged: {
    title: "Автоматически слитые файлы",
    intro: "Эти файлы пришли с удалённого репозитория и слились с вашей работой без принятия решений.",
    pathsLabel_one: "Автоматически слит {{count}} файл",
    pathsLabel_few: "Автоматически слито {{count}} файла",
    pathsLabel_many: "Автоматически слито {{count}} файлов",
    pathsLabel_other: "Автоматически слито {{count}} файлов",
    morePaths_one: "и ещё {{count}} файл",
    morePaths_few: "и ещё {{count}} файла",
    morePaths_many: "и ещё {{count}} файлов",
    morePaths_other: "и ещё {{count}} файлов",
    stagedHint: "Они уже в индексе; список изменений позволит закоммитить их или вернуть любой из них обратно.",
    done: "Готово",
  },
  fetchFailedRemotes: "Ошибка: {{names}}",
  fetchUnreachedRemotes: "Не опрошены: {{names}}",
  updateStashChanges: "Поместить локальные изменения в stash",
  updateStashChangesDesc: "Отложить незакоммиченные изменения на время обновления и вернуть их после",
  updateStashNothing: "Нет незакоммиченных изменений для откладывания",
  updateStashTracked_one: "Будет отложен {{count}} отслеживаемый файл",
  updateStashTracked_few: "Будет отложено {{count}} отслеживаемых файла",
  updateStashTracked_many: "Будет отложено {{count}} отслеживаемых файлов",
  updateStashTracked_other: "Будет отложено {{count}} отслеживаемых файлов",
  updateStashUntracked_one: "{{count}} неотслеживаемый файл останется на месте",
  updateStashUntracked_few: "{{count}} неотслеживаемых файла останутся на месте",
  updateStashUntracked_many: "{{count}} неотслеживаемых файлов останутся на месте",
  updateStashUntracked_other: "{{count}} неотслеживаемых файлов останутся на месте",
  updateStashUntrackedNote: "Неотслеживаемые файлы не откладываются, поэтому входящая ветка, добавляющая один из них, всё ещё может остановить обновление",
  updateCleanDeleted: "Удалить ветки, удалённые на удалённом репозитории",
  updateCleanDeletedDesc: "Удалить локальные ветки, чьи удалённые ветки были удалены",
  updateCleanRowProtected: "Защищённая ветка — сохранена",
  updateCleanRowCurrent: "Сейчас извлечена — сохранена",
  updateCleanMore_one: "и ещё {{count}}",
  updateCleanMore_few: "и ещё {{count}}",
  updateCleanMore_many: "и ещё {{count}}",
  updateCleanMore_other: "и ещё {{count}}",
  updateCleanEmpty: "Ни у одной локальной ветки удалённая ветка не удалена",
  updateCleanPruneWarning: "Не удалось спросить у Git, какие отслеживающие удалённые ссылки устарели, поэтому этот список может быть неполным",
  updatePreviewUnavailable: "Предпросмотр обновления не удалось прочитать, поэтому эти параметры недоступны",
  updateResultDeleted_one: "Удалена {{count}} ветка",
  updateResultDeleted_few: "Удалено {{count}} ветки",
  updateResultDeleted_many: "Удалено {{count}} веток",
  updateResultDeleted_other: "Удалено {{count}} веток",
  updateResultPruned_one: "Удалена {{count}} отслеживающая удалённая ссылка",
  updateResultPruned_few: "Удалено {{count}} отслеживающие удалённые ссылки",
  updateResultPruned_many: "Удалено {{count}} отслеживающих удалённых ссылок",
  updateResultPruned_other: "Удалено {{count}} отслеживающих удалённых ссылок",
  updateResultSkipped_one: "Пропущена {{count}} ветка",
  updateResultSkipped_few: "Пропущено {{count}} ветки",
  updateResultSkipped_many: "Пропущено {{count}} веток",
  updateResultSkipped_other: "Пропущено {{count}} веток",
  updateResultSkipRow: "{{branch}} — сохранена: {{reason}}",
  updateResultSkipBare: "{{branch}} — сохранена",
  updateResultNewlyGone: "{{names}} подошли только после того, как этот запуск удалил устаревшие ссылки, поэтому их не было в списке выше",
  pushTitle: "Отправка (push)",
  pushUpToHere: "Отправить всё до сюда",
  pushPreview: "Коммиты для отправки",
  pushPreviewEmpty: "Отправлять нечего",
  pushPreviewMore_one: "Перечислен только {{count}} самый свежий коммит",
  pushPreviewMore_few: "Перечислены только {{count}} самых свежих коммита",
  pushPreviewMore_many: "Перечислены только {{count}} самых свежих коммитов",
  pushPreviewMore_other: "Перечислены только {{count}} самых свежих коммитов",
  pushPreviewForeignMark: "Автор — {{name}}, не вы",
  pushPreviewForeignLegend: "* Автор — другой человек",
  branchLabel: "Ветка",
  remoteLabel: "Удалённый репозиторий",
  noRemotes: "Удалённые репозитории не настроены",
  configureRemote: "Настроить удалённый репозиторий…",
  pushFlags: "Параметры отправки",
  setUpstream: "Назначить вышестоящую ветку",
  setUpstreamDesc: "Запомнить удалённую ветку как вышестоящую",
  forceWithLease: "Принудительно с lease",
  forceWithLeaseDesc: "Риск: переписывает удалённую ветку, но прерывается, если она сдвинулась с тех пор",
  tagsLabel: "Отправка тегов",
  tagsNone: "Нет",
  tagsAll: "Все",
  tagsCurrent: "Текущая ветка",
  pushDone: "{{branch}} отправлена",
  pushNoUpstream: "Вышестоящая ветка не настроена. Выполните: {{command}}",
  pushRejectedTitle: "Отправка отклонена",
  pushRejectedBody: "На удалённом репозитории есть коммиты, которых у вас ещё нет. Обновите ветку, затем отправьте снова.",
  pushRejectedRebase: "Получить и выполнить перебазу, затем отправить",
  pushRejectedMerge: "Получить и слить, затем отправить",
  pushRejectedForce: "Принудительно с lease",
  pushRejectedApply: "Обновить и отправить",
  forceNotEnabled: "не включено в параметрах отправки",
  pushRejectedRemember: "Запомнить этот выбор",
  pushRejectedRememberGlobal: "Использовать как стратегию обновления для репозиториев без собственной настройки",
  pushRejectedRememberRepo: "У этого репозитория своя стратегия обновления, поэтому изменится только она",
  pushRejectedRememberNoForce: "Переписывание удалённой ветки остаётся решением на каждую отправку",
  pushAutoUpdating: "На удалённом репозитории более свежие коммиты — обновление с помощью {{strategy}} и повторная отправка",
  pushRejectedRememberGroup: "Выборы для запоминания",
  pushRejectedAutoUpdate: "В следующий раз обновить и повторить автоматически",
  pushRejectedAutoUpdateGlobal: "Больше не спрашивать для репозиториев без собственной настройки",
  pushRejectedAutoUpdateRepo: "У этого репозитория своя настройка, поэтому изменится только она",
};
