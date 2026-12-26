/**
 * Copy for the `rebase` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const rebase_en = {
        title: 'Interactive Rebase',
        subtitle: '{{count}} commit(s) onto {{upstream}}',
        truncated: 'Only commits already loaded in the Log are listed. Scroll the Log to load more before starting.',
        upstream: 'Upstream',
        action: 'Action',
        summary: 'Commit',
        pick: 'Pick',
        reword: 'Reword',
        edit: 'Edit',
        squash: 'Squash',
        fixup: 'Fixup',
        drop: 'Drop',
        moveUp: 'Move up',
        moveDown: 'Move down',
        dragHandle: 'Drag to reorder',
        errEmpty: 'Add at least one commit to the rebase',
        errNoKept: 'Keep at least one commit',
        errLeadingSquash: 'The first commit cannot be squashed or fixed up',
        errNoPrevious: 'Squash/fixup needs a kept commit above it',
        start: 'Start Rebase',
        started: 'Rebase started',
        conflictNote: 'The rebase stopped on conflicts; resolve them, then continue from the banner.',
        // The banner's position counter. A key rather than a `done/total` template
        // literal in the component: a locale decides whether the two figures are
        // joined by a slash, a space or a word, and which one it names first — the
        // same reason every `{{count}}` sentence in the catalog is a key.
        pauseProgress: 'step {{done}} of {{total}}',
        // Skip-at-an-edit-stop and abort-at-a-pause confirmations. Each body says
        // the same three things in the order the user needs it: which commit, what
        // the click throws away, and that nothing will bring it back. The last
        // clause is load-bearing — at a pause `git rebase --skip` deletes the staged
        // work and `--abort` deletes it too, both while reporting no problem, and the
        // scope of each is measured rather than assumed: Skip takes the whole staged
        // set (a staged file the rebase never touched goes with it), Abort resets the
        // tracked files including unstaged edits, and neither touches an untracked
        // file (`.tmp/r77skip`, `.tmp/r77abort.py`, `.tmp/r77abort2.py`,
        // `.tmp/r77abort3.py`, `.tmp/r77abort4.py`, `.tmp/r77skip2.py`, cited on
        // `RebasePause`). The dialog is the only place the step can still be refused,
        // and no undo record exists while the sequencer is alive
        // (`core/src/app/oplog.rs`).
        skipEditTitle: 'Skip the commit being edited?',
        skipEditBody: 'You are editing {{hash}}. Skip discards every change you have staged, in that commit or any other file, and replays the rest of the rebase without that edit. Git reports no problem, and nothing restores what was discarded.',
        // The same sentence without a commit name. `RebasePauseDto.commit` is
        // optional on the wire (the `--apply` backend names nothing), so a skip
        // guard must still render a full warning if the field is absent — an empty
        // hash would read as a different commit.
        skipEditBodyNoHash: 'You are editing a commit in this rebase. Skip discards every change you have staged, in that commit or any other file, and replays the rest of the rebase without that edit. Git reports no problem, and nothing restores what was discarded.',
        // Abort at an edit stop: the branch going back is what the user asked for,
        // so the sentence keeps it and puts the loss beside it. Measured, `--abort`
        // resets the tracked files wholesale — an unrelated unstaged edit is reverted
        // with them — which is why the scope is stated rather than the loss being
        // limited to "what you staged", and why untracked files are named as safe: a
        // user who wrote a new file during the stop would otherwise assume it is gone.
        abortEditTitle: 'Abort the rebase and lose this edit?',
        abortEditBody: 'You are editing {{hash}}. Abort puts the branch back where it was before the rebase and discards every uncommitted change to a tracked file, staged or not. Untracked files are left alone. Git reports no problem, and nothing restores what was discarded.',
        abortEditBodyNoHash: 'You are editing a commit in this rebase. Abort puts the branch back where it was before the rebase and discards every uncommitted change to a tracked file, staged or not. Untracked files are left alone. Git reports no problem, and nothing restores what was discarded.',
        // Abort at any other pause: a conflict stop, a `break` stop, the `--apply`
        // backend, or a sequencer the engine could not classify. The generic abort
        // copy (`conflict.abortBody`) promises only that the *branch* returns, and
        // measured, that is exactly where it misleads: the resolutions made for the
        // stopped commit go with it. The body stays neutral about *what* the changes
        // are — this arm covers stops where staged work is not a conflict resolution —
        // and the title says "uncommitted changes" for the same reason, so the warning
        // is true whichever stop the user is standing in. The no-hash sentence says
        // "not finished" rather than "stopped": no commit named means no measured stop,
        // and that sentence is also what an abort during a replay prints.
        abortPauseTitle: 'Abort the rebase and discard uncommitted changes?',
        abortPauseBody: 'The rebase is stopped at {{hash}}. Abort puts the branch back where it was before the rebase and discards every uncommitted change to a tracked file, staged or not. Untracked files are left alone. Git reports no problem, and nothing restores what was discarded.',
        // Same sentence for the states that name no commit (the `--apply` backend, a
        // `break` stop, a replay): the rebase is still unfinished, so the warning
        // cannot quietly shrink to the title.
        abortPauseBodyNoHash: 'This rebase is not finished. Abort puts the branch back where it was before the rebase and discards every uncommitted change to a tracked file, staged or not. Untracked files are left alone. Git reports no problem, and nothing restores what was discarded.',
        // Skip at a stop that is not an edit, when the snapshot still holds
        // uncommitted work outside the conflicted paths. Round 85 measured why this
        // arm exists: `.tmp/r85-skipfacts.log` S3 reverts an *unstaged* edit to a file
        // the dropped commit never mentions, and S5 undoes a *staged* deletion — both
        // while git prints `Successfully rebased and updated refs/heads/main.` The
        // sentence cannot reuse `skipEditBody`, which claims the user is editing a
        // commit, so it names the one thing that is true at this stop: a commit is
        // dropped, and other work goes with it. Scope wording follows the measurements
        // (tracked files, staged or unstaged), and untracked files are named safe
        // because S4 measured one surviving untouched.
        skipRiskTitle: 'Skip this commit and discard your other changes?',
        skipRiskBody: '{{hash}} will be dropped from the rebase, and skipping also discards your other uncommitted changes to tracked files, staged or not. Untracked files are left alone. Git reports no problem, and nothing restores what was discarded.',
        // Same sentence for the states that name no commit (`--apply`, a `break` stop,
        // a replay): "this commit is dropped" needs a name, so it says which without
        // inventing one.
        skipRiskBodyNoHash: 'This commit will be dropped from the rebase, and skipping also discards your other uncommitted changes to tracked files, staged or not. Untracked files are left alone. Git reports no problem, and nothing restores what was discarded.',
        // The named tail. Each of the four bodies above already states the scope and
        // the absence of recovery, so this sentence adds only the names and repeats
        // neither claim — a dialog that says 「cannot be recovered」 twice for one
        // decision reads as noise, and `resetConfirmCopy` sets the precedent that a
        // named disclosure carries the claim by itself. Paths come from the same
        // snapshot rows the engine's guard counts (`rebaseStepRiskPaths`), so what the
        // dialog names and what the guard refuses cannot disagree. One path rides
        // `{{path}}`; several ride the `{{paths}}` list cut to `DISCARD_PATHS_NAMED`
        // with the remainder counted, because a confirm dialog does not scroll.
        atRiskOne: 'It includes your changes in {{path}}.',
        atRiskMany_one: 'It includes your changes in {{count}} file: {{paths}}.',
        atRiskMany_other: 'It includes your changes in {{count}} files: {{paths}}.',
        atRiskMore_one: 'and {{count}} more',
        atRiskMore_other: 'and {{count}} more',
        noRange: 'Select a commit in the Log first',
        rootCommit: 'Cannot rebase from the root commit',
        invalid_todo: 'The rebase todo list is invalid',
        menuSquashCommits: 'Squash Commits',
        menuFixup: 'Fixup',
        menuSquashInto: 'Squash Into',
        hintCurrentBranch: 'Only available in the current branch view',
        hintFiltered: 'Only available with the default sort and no filters',
        hintTruncated: 'Load the full history before using this shortcut',
        hintContiguous: 'Select a contiguous range on the same first-parent line',
        hintSelectTwo: 'Select at least two commits',
        hintNoTarget: 'No older commit on this line to squash into',
        hintMerge: 'Merge commits cannot be combined with these shortcuts',
        hintParentMissing: "Load more history to see this commit's parent",
      };

export const rebase_zh = {
        title: '交互式变基',
        subtitle: '{{count}} 个提交变基到 {{upstream}}',
        truncated: '仅列出 Log 中已加载的提交；如需完整范围，请先在 Log 中滚动加载。',
        upstream: '上游',
        action: '动作',
        summary: '提交',
        pick: 'Pick',
        reword: 'Reword',
        edit: 'Edit',
        squash: 'Squash',
        fixup: 'Fixup',
        drop: 'Drop',
        moveUp: '上移',
        moveDown: '下移',
        dragHandle: '拖动以调整顺序',
        errEmpty: '请至少添加一个提交',
        errNoKept: '至少保留一个提交',
        errLeadingSquash: '第一个提交不能 squash 或 fixup',
        errNoPrevious: 'squash/fixup 需要上方存在保留的提交',
        start: '开始变基',
        started: '变基已开始',
        conflictNote: '变基因冲突停止；解决冲突后从横幅继续。',
        // 横幅上的进度计数。用文案键而不是组件里拼 `done/total`：两个数字用什么连接、
        // 谁在前，由语言自己决定——目录里每条 `{{count}}` 句子都是这个理由。
        pauseProgress: '第 {{done}}/{{total}} 步',
        // 编辑停点的跳过确认，与暂停停点的中止确认。每句正文都按用户需要的顺序说同三件
        // 事：哪个提交、这一次点击丢掉什么、没有回退路径。最后一句是必要的——在暂停点上
        // `git rebase --skip` 会删掉已暂存内容，`--abort` 同样会删，而且两者都不报错。丢弃
        // 的范围是量出来的而不是猜的：跳过带走整个暂存区（连变基没碰过的暂存文件一起没了），
        // 中止则连同未暂存的修改一起重置被跟踪文件，两者都不动未跟踪文件（实测
        // `.tmp/r77skip`、`.tmp/r77abort.py`、`.tmp/r77abort2.py`、`.tmp/r77abort3.py`、
        // `.tmp/r77abort4.py`、`.tmp/r77skip2.py`，已写进 `RebasePause` 文档）。弹窗是这个
        // 步骤唯一还能被拒绝的地方，而序列化器存活期间不存在撤销记录（`core/src/app/oplog.rs`）。
        skipEditTitle: '跳过正在编辑的提交？',
        skipEditBody: '你正在编辑 {{hash}}。跳过会丢弃你已暂存的全部改动——不管是这个提交的还是其他文件的——并在不含该修改的情况下继续变基。Git 不会报告任何问题，被丢弃的内容也无法恢复。',
        // 无提交名的同句：`RebasePauseDto.commit` 在协议上是可选的（`--apply` 后端不记录
        // 提交），缺字段时也必须给出完整警告，留空哈希会被读成另一个提交。
        skipEditBodyNoHash: '你正在本次变基中编辑一个提交。跳过会丢弃你已暂存的全部改动——不管是这个提交的还是其他文件的——并在不含该修改的情况下继续变基。Git 不会报告任何问题，被丢弃的内容也无法恢复。',
        // 编辑停点的中止：分支回到原处正是用户想要的，所以这句保留它，把代价并列说出。
        // 实测 `--abort` 会整体重置被跟踪文件，连与变基无关的未暂存修改也一并回退，所以这里
        // 写的是范围而不是「你为它暂存的内容」；未跟踪文件单独说明安全，否则停点期间新写文件的人
        // 会以为它也没了。
        abortEditTitle: '中止变基并丢失这次修改？',
        abortEditBody: '你正在编辑 {{hash}}。中止会把分支放回变基之前的位置，并丢弃被跟踪文件的全部未提交改动，无论是否已暂存。未跟踪文件不受影响。Git 不会报告任何问题，被丢弃的内容也无法恢复。',
        abortEditBodyNoHash: '你正在本次变基中编辑一个提交。中止会把分支放回变基之前的位置，并丢弃被跟踪文件的全部未提交改动，无论是否已暂存。未跟踪文件不受影响。Git 不会报告任何问题，被丢弃的内容也无法恢复。',
        // 其他暂停点（冲突停点、break 停点、`--apply` 后端，以及引擎无法归类的序列器）的中止。
        // 通用中止文案（`conflict.abortBody`）只承诺*分支*回到原处，而实测正是在这里误导人：为
        // 停下的提交所做的冲突解决会一起没了。这些停点里暂存的不一定是冲突解决，所以正文不点名
        // 改动是什么，标题也改用「未提交改动」，好让这句话在任意停点都成立。无提交名的那句说
        // 「还没走完」而不是「停在某处」：没点名提交就没有实测意义上的停点，而且这句也是变基
        // 正在重放时中止所打印的那句。
        abortPauseTitle: '中止变基并丢弃未提交的改动？',
        abortPauseBody: '变基停在 {{hash}}。中止会把分支放回变基之前的位置，并丢弃被跟踪文件的全部未提交改动，无论是否已暂存。未跟踪文件不受影响。Git 不会报告任何问题，被丢弃的内容也无法恢复。',
        // 不点名提交的状态（`--apply` 后端、break 停点、正在重放）的同句：变基确实还没走完，
        // 所以警告不能随着标题一起缩小。
        abortPauseBodyNoHash: '本次变基还没走完。中止会把分支放回变基之前的位置，并丢弃被跟踪文件的全部未提交改动，无论是否已暂存。未跟踪文件不受影响。Git 不会报告任何问题，被丢弃的内容也无法恢复。',
        // 非编辑停点上，快照里还留着冲突路径之外的未提交改动时的跳过。第 85 轮量出这一档
        // 必须存在：`.tmp/r85-skipfacts.log` S3 里，一个与被丢弃提交毫无关系的*未暂存*修改被
        // 回退，S5 里一个*已暂存*的删除被撤销——两次 Git 都打印
        // `Successfully rebased and updated refs/heads/main.`。这句不能复用 `skipEditBody`
        // （那句声称用户正在改提交），只说这个停点上确实成立的事：丢掉一个提交，且别的工作会
        // 一起没了。范围用词跟实测一致（被跟踪文件，无论是否暂存），未跟踪文件说明安全，因为
        // S4 量到它完好存活。
        skipRiskTitle: '跳过该提交并丢弃你的其他改动？',
        skipRiskBody: '{{hash}} 会从本次变基中被丢弃，而跳过同时会丢弃你对被跟踪文件的其他未提交改动，无论是否已暂存。未跟踪文件不受影响。Git 不会报告任何问题，被丢弃的内容也无法恢复。',
        // 不点名提交的状态（`--apply`、break 停点、正在重放）的同句：「这个提交会被丢弃」需要
        // 名字，所以只说有哪个而没有名字，不编一个。
        skipRiskBodyNoHash: '本次变基会丢弃这个提交，而跳过同时会丢弃你对被跟踪文件的其他未提交改动，无论是否已暂存。未跟踪文件不受影响。Git 不会报告任何问题，被丢弃的内容也无法恢复。',
        // 点名尾巴。上面四句正文都已经说过范围、也说过没有回退路径，所以这句只补名字，两样都
        // 不重说——一次决定说两遍「无法恢复」只会变成噪音，而 `resetConfirmCopy` 已立下先例：
        // 点名本身就是那句声明。路径来自引擎守卫数的是同一份快照行（`rebaseStepRiskPaths`），
        // 所以弹窗点名的和守卫拒绝的不会各说各话。一个路径走 `{{path}}`；多个走 `{{paths}}`
        // 列表，按 `DISCARD_PATHS_NAMED` 截断并把余下的计数——确认框不能滚动。
        atRiskOne: '其中包含 {{path}} 里你的改动。',
        atRiskMany_one: '其中包含 {{count}} 个文件里你的改动：{{paths}}。',
        atRiskMany_other: '其中包含 {{count}} 个文件里你的改动：{{paths}}。',
        atRiskMore_one: '等 {{count}} 个',
        atRiskMore_other: '等 {{count}} 个',
        noRange: '请先在 Log 中选择提交',
        rootCommit: '根提交无法作为变基起点',
        invalid_todo: '变基任务列表不合法',
        menuSquashCommits: 'Squash 合并所选提交',
        menuFixup: 'Fixup 并入父提交',
        menuSquashInto: 'Squash 并入…',
        hintCurrentBranch: '仅当前分支视图可用',
        hintFiltered: '仅在默认排序且无筛选时可用',
        hintTruncated: '请先加载完整历史后再使用此快捷操作',
        hintContiguous: '请在同一第一父提交链上选择连续提交',
        hintSelectTwo: '请至少选择两个提交',
        hintNoTarget: '此链上没有更早的提交可并入',
        hintMerge: '合并提交不能用于此快捷操作',
        hintParentMissing: '请加载更多历史以查看此提交的父提交',
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const rebase_zhTW = {
  title: "互動式變基",
  subtitle: "{{count}} 個提交變基到 {{upstream}}",
  truncated: "僅列出 Log 中已載入的提交；如需完整範圍，請先在 Log 中滾動載入。",
  upstream: "上游",
  action: "動作",
  summary: "提交",
  pick: "Pick",
  reword: "Reword",
  edit: "Edit",
  squash: "Squash",
  fixup: "Fixup",
  drop: "Drop",
  moveUp: "上移",
  moveDown: "下移",
  dragHandle: "拖動以調整順序",
  errEmpty: "請至少新增一個提交",
  errNoKept: "至少保留一個提交",
  errLeadingSquash: "第一個提交不能 squash 或 fixup",
  errNoPrevious: "squash/fixup 需要上方存在保留的提交",
  start: "開始變基",
  started: "變基已開始",
  conflictNote: "變基因衝突停止；解決衝突後從橫幅繼續。",
  pauseProgress: "第 {{done}}/{{total}} 步",
  skipEditTitle: "跳過正在編輯的提交？",
  skipEditBody: "你正在編輯 {{hash}}。跳過會丟棄你已暫存的全部改動——不管是這個提交的還是其他檔案的——並在不含該修改的情況下繼續變基。Git 不會報告任何問題，被丟棄的內容也無法恢復。",
  skipEditBodyNoHash: "你正在本次變基中編輯一個提交。跳過會丟棄你已暫存的全部改動——不管是這個提交的還是其他檔案的——並在不含該修改的情況下繼續變基。Git 不會報告任何問題，被丟棄的內容也無法恢復。",
  abortEditTitle: "中止變基並丟失這次修改？",
  abortEditBody: "你正在編輯 {{hash}}。中止會把分支放回變基之前的位置，並丟棄被跟蹤檔案的全部未提交改動，無論是否已暫存。未跟蹤檔案不受影響。Git 不會報告任何問題，被丟棄的內容也無法恢復。",
  abortEditBodyNoHash: "你正在本次變基中編輯一個提交。中止會把分支放回變基之前的位置，並丟棄被跟蹤檔案的全部未提交改動，無論是否已暫存。未跟蹤檔案不受影響。Git 不會報告任何問題，被丟棄的內容也無法恢復。",
  abortPauseTitle: "中止變基並丟棄未提交的改動？",
  abortPauseBody: "變基停在 {{hash}}。中止會把分支放回變基之前的位置，並丟棄被跟蹤檔案的全部未提交改動，無論是否已暫存。未跟蹤檔案不受影響。Git 不會報告任何問題，被丟棄的內容也無法恢復。",
  abortPauseBodyNoHash: "本次變基還沒走完。中止會把分支放回變基之前的位置，並丟棄被跟蹤檔案的全部未提交改動，無論是否已暫存。未跟蹤檔案不受影響。Git 不會報告任何問題，被丟棄的內容也無法恢復。",
  skipRiskTitle: "跳過該提交併丟棄你的其他改動？",
  skipRiskBody: "{{hash}} 會從本次變基中被丟棄，而跳過同時會丟棄你對被跟蹤檔案的其他未提交改動，無論是否已暫存。未跟蹤檔案不受影響。Git 不會報告任何問題，被丟棄的內容也無法恢復。",
  skipRiskBodyNoHash: "本次變基會丟棄這個提交，而跳過同時會丟棄你對被跟蹤檔案的其他未提交改動，無論是否已暫存。未跟蹤檔案不受影響。Git 不會報告任何問題，被丟棄的內容也無法恢復。",
  atRiskOne: "其中包含 {{path}} 裡你的改動。",
  atRiskMany_other: "其中包含 {{count}} 個檔案裡你的改動：{{paths}}。",
  atRiskMore_other: "等 {{count}} 個",
  noRange: "請先在 Log 中選擇提交",
  rootCommit: "根提交無法作為變基起點",
  invalid_todo: "變基任務列表不合法",
  menuSquashCommits: 'Squash 合併所選提交',
  menuFixup: 'Fixup 併入父提交',
  menuSquashInto: 'Squash 併入…',
  hintCurrentBranch: '僅目前分支檢視可用',
  hintFiltered: '僅在預設排序且無篩選時可用',
  hintTruncated: '請先載入完整歷史後再使用此快捷操作',
  hintContiguous: '請在同一第一父提交鏈上選擇連續提交',
  hintSelectTwo: '請至少選擇兩個提交',
  hintNoTarget: '此鏈上沒有更早的提交可併入',
  hintMerge: '合併提交不能用於此快捷操作',
  hintParentMissing: '請載入更多歷史以查看此提交的父提交',
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const rebase_jaJP = {
  title: "対話型リベース",
  subtitle: "{{count}} 件のコミットを {{upstream}} の上に",
  truncated: "ログにすでに読み込まれているコミットのみ表示します。開始前にログをスクロールして読み込んでください。",
  upstream: "上流",
  action: "操作",
  summary: "コミット",
  pick: "Pick",
  reword: "Reword",
  edit: "Edit",
  squash: "Squash",
  fixup: "Fixup",
  drop: "Drop",
  moveUp: "上へ移動",
  moveDown: "下へ移動",
  dragHandle: "ドラッグで並べ替え",
  errEmpty: "リベースに 1 件以上のコミットを追加してください",
  errNoKept: "少なくとも 1 件のコミットを残してください",
  errLeadingSquash: "先頭のコミットを squash や fixup にすることはできません",
  errNoPrevious: "Squash/fixup はその上に残すコミットが必要です",
  start: "リベースを開始",
  started: "リベースを開始しました",
  conflictNote: "リベースは競合で停止しました。解決してからバナーで続けてください。",
  pauseProgress: "ステップ {{done}} / {{total}}",
  skipEditTitle: "編集中のコミットをスキップしますか？",
  skipEditBody: "{{hash}} を編集中です。スキップすると、そのコミットの分も含め、ステージした変更がすべて破棄され、その編集なしでリベースの続きが再適用されます。git は問題を報告せず、破棄されたものを復元する方法はありません。",
  skipEditBodyNoHash: "このリベースでコミットを編集中です。スキップすると、そのコミットの分も含め、ステージした変更がすべて破棄され、その編集なしでリベースの続きが再適用されます。git は問題を報告せず、破棄されたものを復元する方法はありません。",
  abortEditTitle: "リベースを中止してこの編集を捨てますか？",
  abortEditBody: "{{hash}} を編集中です。中止するとブランチはリベース前の位置に戻り、ステージの有無にかかわらず追跡ファイルへの未コミットの変更がすべて破棄されます。未追跡ファイルはそのままです。git は問題を報告せず、破棄されたものを復元する方法はありません。",
  abortEditBodyNoHash: "このリベースでコミットを編集中です。中止するとブランチはリベース前の位置に戻り、ステージの有無にかかわらず追跡ファイルへの未コミットの変更がすべて破棄されます。未追跡ファイルはそのままです。git は問題を報告せず、破棄されたものを復元する方法はありません。",
  abortPauseTitle: "リベースを中止して未コミットの変更を破棄しますか？",
  abortPauseBody: "リベースは {{hash}} で停止中です。中止するとブランチはリベース前の位置に戻り、ステージの有無にかかわらず追跡ファイルへの未コミットの変更がすべて破棄されます。未追跡ファイルはそのままです。git は問題を報告せず、破棄されたものを復元する方法はありません。",
  abortPauseBodyNoHash: "このリベースは未完了です。中止するとブランチはリベース前の位置に戻り、ステージの有無にかかわらず追跡ファイルへの未コミットの変更がすべて破棄されます。未追跡ファイルはそのままです。git は問題を報告せず、破棄されたものを復元する方法はありません。",
  skipRiskTitle: "このコミットをスキップして他の変更も破棄しますか？",
  skipRiskBody: "{{hash}} はリベースから除外され、スキップすると追跡ファイルに対するその他の未コミットの変更もステージの有無にかかわらず破棄されます。未追跡ファイルはそのままです。git は問題を報告せず、破棄されたものを復元する方法はありません。",
  skipRiskBodyNoHash: "このコミットはリベースから除外され、スキップすると追跡ファイルに対するその他の未コミットの変更もステージの有無にかかわらず破棄されます。未追跡ファイルはそのままです。git は問題を報告せず、破棄されたものを復元する方法はありません。",
  atRiskOne: "{{path}} にあなたの変更が含まれています。",
  atRiskMany_other: "{{count}} 個のファイルにあなたの変更が含まれています: {{paths}}。",
  atRiskMore_other: "ほか {{count}} 件",
  noRange: "まずログでコミットを選択してください",
  rootCommit: "ルートコミットからのリベースはできません",
  invalid_todo: "リベースの todo リストが無効です",
  menuSquashCommits: '選択したコミットを Squash',
  menuFixup: 'Fixup（親コミットへ統合）',
  menuSquashInto: 'Squash 先…',
  hintCurrentBranch: '現在のブランチビューでのみ使用できます',
  hintFiltered: '既定の並び順でフィルターなしのときのみ使用できます',
  hintTruncated: 'このショートカットを使う前に履歴を最後まで読み込んでください',
  hintContiguous: '同じ first-parent の線上で連続するコミットを選択してください',
  hintSelectTwo: 'コミットを 2 件以上選択してください',
  hintNoTarget: 'この線に統合先となる古いコミットがありません',
  hintMerge: 'マージコミットはこのショートカットで結合できません',
  hintParentMissing: '親コミットを表示するには履歴をさらに読み込んでください',
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const rebase_koKR = {
  title: "대화형 리베이스",
  subtitle: "커밋 {{count}}개를 {{upstream}}(으)로 리베이스",
  truncated: "Log에 이미 불러온 커밋만 나열됩니다. 시작 전에 Log를 스크롤해 더 불러오십시오.",
  upstream: "업스트림",
  action: "동작",
  summary: "커밋",
  pick: "Pick",
  reword: "Reword",
  edit: "Edit",
  squash: "Squash",
  fixup: "Fixup",
  drop: "Drop",
  moveUp: "위로 이동",
  moveDown: "아래로 이동",
  dragHandle: "드래그하여 순서 변경",
  errEmpty: "리베이스에 커밋을 하나 이상 추가하십시오",
  errNoKept: "커밋을 하나 이상 유지하십시오",
  errLeadingSquash: "첫 번째 커밋은 squash하거나 fixup할 수 없습니다",
  errNoPrevious: "squash/fixup은 위에 유지되는 커밋이 있어야 합니다",
  start: "리베이스 시작",
  started: "리베이스가 시작되었습니다",
  conflictNote: "리베이스가 충돌에서 중지되었습니다. 충돌을 해결한 뒤 배너에서 계속하십시오.",
  pauseProgress: "{{total}}단계 중 {{done}}단계",
  skipEditTitle: "편집 중인 커밋을 건너뛸까요?",
  skipEditBody: "{{hash}}를 편집 중입니다. 건너뛰면 해당 커밋이든 다른 파일이든 스테이징한 모든 변경이 버려지고, 그 편집 없이 나머지 리베이스가 다시 실행됩니다. Git은 아무 문제도 보고하지 않으며, 버려진 것을 복구할 방법은 없습니다.",
  skipEditBodyNoHash: "이 리베이스에서 커밋을 편집 중입니다. 건너뛰면 해당 커밋이든 다른 파일이든 스테이징한 모든 변경이 버려지고, 그 편집 없이 나머지 리베이스가 다시 실행됩니다. Git은 아무 문제도 보고하지 않으며, 버려진 것을 복구할 방법은 없습니다.",
  abortEditTitle: "리베이스를 중단하고 이 편집을 잃을까요?",
  abortEditBody: "{{hash}}를 편집 중입니다. 중단하면 브랜치를 리베이스 전 위치로 되돌리고, 스테이징 여부와 관계없이 추적되는 파일의 모든 미커밋 변경을 버립니다. 추적되지 않은 파일은 그대로 둡니다. Git은 아무 문제도 보고하지 않으며, 버려진 것을 복구할 방법은 없습니다.",
  abortEditBodyNoHash: "이 리베이스에서 커밋을 편집 중입니다. 중단하면 브랜치를 리베이스 전 위치로 되돌리고, 스테이징 여부와 관계없이 추적되는 파일의 모든 미커밋 변경을 버립니다. 추적되지 않은 파일은 그대로 둡니다. Git은 아무 문제도 보고하지 않으며, 버려진 것을 복구할 방법은 없습니다.",
  abortPauseTitle: "리베이스를 중단하고 미커밋 변경을 버릴까요?",
  abortPauseBody: "리베이스가 {{hash}}에서 중지되어 있습니다. 중단하면 브랜치를 리베이스 전 위치로 되돌리고, 스테이징 여부와 관계없이 추적되는 파일의 모든 미커밋 변경을 버립니다. 추적되지 않은 파일은 그대로 둡니다. Git은 아무 문제도 보고하지 않으며, 버려진 것을 복구할 방법은 없습니다.",
  abortPauseBodyNoHash: "이 리베이스는 끝나지 않았습니다. 중단하면 브랜치를 리베이스 전 위치로 되돌리고, 스테이징 여부와 관계없이 추적되는 파일의 모든 미커밋 변경을 버립니다. 추적되지 않은 파일은 그대로 둡니다. Git은 아무 문제도 보고하지 않으며, 버려진 것을 복구할 방법은 없습니다.",
  skipRiskTitle: "이 커밋을 건너뛰고 다른 변경을 버릴까요?",
  skipRiskBody: "{{hash}}가 리베이스에서 삭제되며, 건너뛰면 스테이징 여부와 관계없이 추적되는 파일에 대한 다른 미커밋 변경도 함께 버려집니다. 추적되지 않은 파일은 그대로 둡니다. Git은 아무 문제도 보고하지 않으며, 버려진 것을 복구할 방법은 없습니다.",
  skipRiskBodyNoHash: "이 커밋이 리베이스에서 삭제되며, 건너뛰면 스테이징 여부와 관계없이 추적되는 파일에 대한 다른 미커밋 변경도 함께 버려집니다. 추적되지 않은 파일은 그대로 둡니다. Git은 아무 문제도 보고하지 않으며, 버려진 것을 복구할 방법은 없습니다.",
  atRiskOne: "여기에는 {{path}}의 변경이 포함됩니다.",
  atRiskMany_other: "여기에는 {{count}}개 파일의 변경이 포함됩니다: {{paths}}.",
  atRiskMore_other: "외 {{count}}개",
  noRange: "먼저 Log에서 커밋을 선택하십시오",
  rootCommit: "루트 커밋에서는 리베이스할 수 없습니다",
  invalid_todo: "리베이스 todo 목록이 유효하지 않습니다",
  menuSquashCommits: '선택한 커밋 Squash',
  menuFixup: 'Fixup(부모 커밋에 통합)',
  menuSquashInto: 'Squash 대상 선택…',
  hintCurrentBranch: '현재 브랜치 보기에서만 사용할 수 있습니다',
  hintFiltered: '기본 정렬이며 필터가 없을 때만 사용할 수 있습니다',
  hintTruncated: '이 단축키를 쓰기 전에 전체 기록을 불러오세요',
  hintContiguous: '같은 first-parent 선상의 연속된 커밋을 선택하세요',
  hintSelectTwo: '커밋을 두 개 이상 선택하세요',
  hintNoTarget: '이 선상에 통합할 더 이른 커밋이 없습니다',
  hintMerge: '병합 커밋은 이 단축키로 합칠 수 없습니다',
  hintParentMissing: '부모 커밋을 보려면 기록을 더 불러오세요',
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const rebase_deDE = {
  title: "Interaktiver Rebase",
  subtitle: "{{count}} Commit(s) auf {{upstream}} setzen",
  truncated: "Es sind nur Commits aufgelistet, die bereits im Protokoll geladen sind. Scrollen Sie im Protokoll, um weitere zu laden, bevor Sie starten.",
  upstream: "Upstream",
  action: "Aktion",
  summary: "Commit",
  pick: "Pick",
  reword: "Reword",
  edit: "Edit",
  squash: "Squash",
  fixup: "Fixup",
  drop: "Drop",
  moveUp: "Nach oben",
  moveDown: "Nach unten",
  dragHandle: "Ziehen zum Neuordnen",
  errEmpty: "Fügen Sie mindestens einen Commit zum Rebase hinzu",
  errNoKept: "Behalten Sie mindestens einen Commit",
  errLeadingSquash: "Der erste Commit kann nicht squasht oder fixup-verarbeitet werden",
  errNoPrevious: "Squash/Fixup benötigt darüber einen behaltenen Commit",
  start: "Rebase starten",
  started: "Rebase gestartet",
  conflictNote: "Der Rebase ist bei Konflikten stehengeblieben; lösen Sie diese und fahren Sie dann über das Banner fort.",
  pauseProgress: "Schritt {{done}} von {{total}}",
  skipEditTitle: "Den gerade bearbeiteten Commit überspringen?",
  skipEditBody: "Sie bearbeiten {{hash}}. „Skip“ verwirft jede Änderung, die Sie vorgemerkt haben – in diesem Commit oder in jeder anderen Datei – und spielt den Rest des Rebases ohne diese Bearbeitung erneut ab. Git meldet keinen Fehler, und nichts stellt das Verworfene wieder her.",
  skipEditBodyNoHash: "Sie bearbeiten einen Commit in diesem Rebase. „Skip“ verwirft jede Änderung, die Sie vorgemerkt haben – in diesem Commit oder in jeder anderen Datei – und spielt den Rest des Rebases ohne diese Bearbeitung erneut ab. Git meldet keinen Fehler, und nichts stellt das Verworfene wieder her.",
  abortEditTitle: "Rebase abbrechen und diese Bearbeitung verlieren?",
  abortEditBody: "Sie bearbeiten {{hash}}. „Abort“ setzt den Branch dorthin zurück, wo er vor dem Rebase war, und verwirft jede nicht committete Änderung an einer verfolgten Datei, gestaged oder nicht. Unverfolgte Dateien bleiben unberührt. Git meldet keinen Fehler, und nichts stellt das Verworfene wieder her.",
  abortEditBodyNoHash: "Sie bearbeiten einen Commit in diesem Rebase. „Abort“ setzt den Branch dorthin zurück, wo er vor dem Rebase war, und verwirft jede nicht committete Änderung an einer verfolgten Datei, gestaged oder nicht. Unverfolgte Dateien bleiben unberührt. Git meldet keinen Fehler, und nichts stellt das Verworfene wieder her.",
  abortPauseTitle: "Rebase abbrechen und nicht committete Änderungen verwerfen?",
  abortPauseBody: "Der Rebase ist bei {{hash}} gestoppt. „Abort“ setzt den Branch dorthin zurück, wo er vor dem Rebase war, und verwirft jede nicht committete Änderung an einer verfolgten Datei, gestaged oder nicht. Unverfolgte Dateien bleiben unberührt. Git meldet keinen Fehler, und nichts stellt das Verworfene wieder her.",
  abortPauseBodyNoHash: "Dieser Rebase ist nicht abgeschlossen. „Abort“ setzt den Branch dorthin zurück, wo er vor dem Rebase war, und verwirft jede nicht committete Änderung an einer verfolgten Datei, gestaged oder nicht. Unverfolgte Dateien bleiben unberührt. Git meldet keinen Fehler, und nichts stellt das Verworfene wieder her.",
  skipRiskTitle: "Diesen Commit überspringen und Ihre anderen Änderungen verwerfen?",
  skipRiskBody: "{{hash}} wird aus dem Rebase entfernt, und das Überspringen verwirft außerdem Ihre anderen nicht committeten Änderungen an verfolgten Dateien, gestaged oder nicht. Unverfolgte Dateien bleiben unberührt. Git meldet keinen Fehler, und nichts stellt das Verworfene wieder her.",
  skipRiskBodyNoHash: "Dieser Commit wird aus dem Rebase entfernt, und das Überspringen verwirft außerdem Ihre anderen nicht committeten Änderungen an verfolgten Dateien, gestaged oder nicht. Unverfolgte Dateien bleiben unberührt. Git meldet keinen Fehler, und nichts stellt das Verworfene wieder her.",
  atRiskOne: "Darin enthalten sind Ihre Änderungen in {{path}}.",
  atRiskMany_one: "Darin enthalten sind Ihre Änderungen in {{count}} Datei: {{paths}}.",
  atRiskMany_other: "Darin enthalten sind Ihre Änderungen in {{count}} Dateien: {{paths}}.",
  atRiskMore_one: "und {{count}} weitere",
  atRiskMore_other: "und {{count}} weitere",
  noRange: "Wählen Sie zuerst einen Commit im Protokoll aus",
  rootCommit: "Von einem Root-Commit kann kein Rebase ausgehen",
  invalid_todo: "Die Rebase-Todo-Liste ist ungültig",
  menuSquashCommits: 'Commits squashen',
  menuFixup: 'Fixup',
  menuSquashInto: 'Squash in …',
  hintCurrentBranch: 'Nur in der Ansicht des aktuellen Branches verfügbar',
  hintFiltered: 'Nur mit Standardsortierung und ohne Filter verfügbar',
  hintTruncated: 'Laden Sie die vollständige Historie, bevor Sie diese Aktion verwenden',
  hintContiguous: 'Wählen Sie einen zusammenhängenden Bereich auf derselben First-Parent-Linie',
  hintSelectTwo: 'Wählen Sie mindestens zwei Commits aus',
  hintNoTarget: 'Kein älterer Commit auf dieser Linie zum Hineinsquashen',
  hintMerge: 'Merge-Commits lassen sich mit diesen Aktionen nicht zusammenfassen',
  hintParentMissing: 'Laden Sie mehr Historie, um den Eltern-Commit zu sehen',
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const rebase_frFR = {
  title: "Rebase interactif",
  subtitle: "{{count}} commit(s) sur {{upstream}}",
  truncated: "Seuls les commits déjà chargés dans le Log sont listés. Faites défiler le Log pour en charger plus avant de commencer.",
  upstream: "Upstream",
  action: "Action",
  summary: "Commit",
  pick: "Pick",
  reword: "Reword",
  edit: "Edit",
  squash: "Squash",
  fixup: "Fixup",
  drop: "Drop",
  moveUp: "Monter",
  moveDown: "Descendre",
  dragHandle: "Faites glisser pour réordonner",
  errEmpty: "Ajoutez au moins un commit au rebase",
  errNoKept: "Gardez au moins un commit",
  errLeadingSquash: "Le premier commit ne peut pas être squashé ni corrigé (fixup)",
  errNoPrevious: "Squash/fixup a besoin d'un commit gardé au-dessus de lui",
  start: "Démarrer le rebase",
  started: "Rebase démarré",
  conflictNote: "Le rebase s'est arrêté sur des conflits ; résolvez-les, puis continuez depuis la bannière.",
  pauseProgress: "étape {{done}} sur {{total}}",
  skipEditTitle: "Passer le commit en cours de modification ?",
  skipEditBody: "Vous modifiez {{hash}}. Passer écarte toute modification préparée, dans ce commit ou tout autre fichier, et rejoue le reste du rebase sans cette modification. Git ne signale aucune erreur et rien ne restaure ce qui a été écarté.",
  skipEditBodyNoHash: "Vous modifiez un commit de ce rebase. Passer écarte toute modification préparée, dans ce commit ou tout autre fichier, et rejoue le reste du rebase sans cette modification. Git ne signale aucune erreur et rien ne restaure ce qui a été écarté.",
  abortEditTitle: "Abandonner le rebase et perdre cette modification ?",
  abortEditBody: "Vous modifiez {{hash}}. Abandonner remet la branche où elle était avant le rebase et écarte toute modification non validée d'un fichier suivi, préparée ou non. Les fichiers non suivis sont laissés en paix. Git ne signale aucune erreur et rien ne restaure ce qui a été écarté.",
  abortEditBodyNoHash: "Vous modifiez un commit de ce rebase. Abandonner remet la branche où elle était avant le rebase et écarte toute modification non validée d'un fichier suivi, préparée ou non. Les fichiers non suivis sont laissés en paix. Git ne signale aucune erreur et rien ne restaure ce qui a été écarté.",
  abortPauseTitle: "Abandonner le rebase et écarter les modifications non validées ?",
  abortPauseBody: "Le rebase est arrêté sur {{hash}}. Abandonner remet la branche où elle était avant le rebase et écarte toute modification non validée d'un fichier suivi, préparée ou non. Les fichiers non suivis sont laissés en paix. Git ne signale aucune erreur et rien ne restaure ce qui a été écarté.",
  abortPauseBodyNoHash: "Ce rebase n'est pas terminé. Abandonner remet la branche où elle était avant le rebase et écarte toute modification non validée d'un fichier suivi, préparée ou non. Les fichiers non suivis sont laissés en paix. Git ne signale aucune erreur et rien ne restaure ce qui a été écarté.",
  skipRiskTitle: "Passer ce commit et écarter vos autres modifications ?",
  skipRiskBody: "{{hash}} sera retiré du rebase, et passer écartera aussi vos autres modifications non validées de fichiers suivis, préparées ou non. Les fichiers non suivis sont laissés en paix. Git ne signale aucune erreur et rien ne restaure ce qui a été écarté.",
  skipRiskBodyNoHash: "Ce commit sera retiré du rebase, et passer écartera aussi vos autres modifications non validées de fichiers suivis, préparées ou non. Les fichiers non suivis sont laissés en paix. Git ne signale aucune erreur et rien ne restaure ce qui a été écarté.",
  atRiskOne: "Cela inclut vos modifications dans {{path}}.",
  atRiskMany_one: "Cela inclut vos modifications dans {{count}} fichier : {{paths}}.",
  atRiskMany_other: "Cela inclut vos modifications dans {{count}} fichiers : {{paths}}.",
  atRiskMore_one: "et {{count}} de plus",
  atRiskMore_other: "et {{count}} de plus",
  noRange: "Sélectionnez d'abord un commit dans le Log",
  rootCommit: "Impossible de rebaser depuis le commit racine",
  invalid_todo: "La liste todo du rebase est invalide",
  menuSquashCommits: 'Squasher les commits',
  menuFixup: 'Fixup',
  menuSquashInto: 'Squasher dans …',
  hintCurrentBranch: 'Disponible uniquement dans la vue de la branche courante',
  hintFiltered: 'Disponible uniquement avec le tri par défaut et sans filtre',
  hintTruncated: 'Chargez tout l’historique avant d’utiliser ce raccourci',
  hintContiguous: 'Sélectionnez une plage contiguë sur la même ligne de premier parent',
  hintSelectTwo: 'Sélectionnez au moins deux commits',
  hintNoTarget: 'Aucun commit plus ancien sur cette ligne où squasher',
  hintMerge: 'Les commits de fusion ne peuvent pas être combinés avec ces raccourcis',
  hintParentMissing: 'Chargez plus d’historique pour voir le parent de ce commit',
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const rebase_esES = {
  title: "Rebase interactivo",
  subtitle: "{{count}} commit(s) sobre {{upstream}}",
  truncated: "Solo se muestran los commits ya cargados en el registro. Desplácese por el registro para cargar más antes de empezar.",
  upstream: "Upstream",
  action: "Acción",
  summary: "Commit",
  pick: "Pick",
  reword: "Reword",
  edit: "Edit",
  squash: "Squash",
  fixup: "Fixup",
  drop: "Drop",
  moveUp: "Subir",
  moveDown: "Bajar",
  dragHandle: "Arrastrar para reordenar",
  errEmpty: "Añada al menos un commit al rebase",
  errNoKept: "Conserve al menos un commit",
  errLeadingSquash: "El primer commit no puede ser squash ni fixup",
  errNoPrevious: "Squash/fixup necesita un commit conservado encima",
  start: "Iniciar rebase",
  started: "Rebase iniciado",
  conflictNote: "El rebase se detuvo en conflictos; resuélvalos y continúe desde el banner.",
  pauseProgress: "paso {{done}} de {{total}}",
  skipEditTitle: "¿Omitir el commit que se está editando?",
  skipEditBody: "Está editando {{hash}}. Omitir descarta todo lo que ha preparado, en ese commit o en cualquier otro archivo, y repite el resto del rebase sin esa edición. Git no informa de ningún problema y nada recupera lo descartado.",
  skipEditBodyNoHash: "Está editando un commit de este rebase. Omitir descarta todo lo que ha preparado, en ese commit o en cualquier otro archivo, y repite el resto del rebase sin esa edición. Git no informa de ningún problema y nada recupera lo descartado.",
  abortEditTitle: "¿Abortar el rebase y perder esta edición?",
  abortEditBody: "Está editando {{hash}}. Abortar deja la rama donde estaba antes del rebase y descarta todo cambio sin confirmar en archivos con seguimiento, preparados o no. Los archivos sin seguimiento se dejan intactos. Git no informa de ningún problema y nada recupera lo descartado.",
  abortEditBodyNoHash: "Está editando un commit de este rebase. Abortar deja la rama donde estaba antes del rebase y descarta todo cambio sin confirmar en archivos con seguimiento, preparados o no. Los archivos sin seguimiento se dejan intactos. Git no informa de ningún problema y nada recupera lo descartado.",
  abortPauseTitle: "¿Abortar el rebase y descartar los cambios sin confirmar?",
  abortPauseBody: "El rebase está detenido en {{hash}}. Abortar deja la rama donde estaba antes del rebase y descarta todo cambio sin confirmar en archivos con seguimiento, preparados o no. Los archivos sin seguimiento se dejan intactos. Git no informa de ningún problema y nada recupera lo descartado.",
  abortPauseBodyNoHash: "Este rebase no ha terminado. Abortar deja la rama donde estaba antes del rebase y descarta todo cambio sin confirmar en archivos con seguimiento, preparados o no. Los archivos sin seguimiento se dejan intactos. Git no informa de ningún problema y nada recupera lo descartado.",
  skipRiskTitle: "¿Omitir este commit y descartar sus otros cambios?",
  skipRiskBody: "{{hash}} se eliminará del rebase, y omitir también descarta sus otros cambios sin confirmar en archivos con seguimiento, preparados o no. Los archivos sin seguimiento se dejan intactos. Git no informa de ningún problema y nada recupera lo descartado.",
  skipRiskBodyNoHash: "Este commit se eliminará del rebase, y omitir también descarta sus otros cambios sin confirmar en archivos con seguimiento, preparados o no. Los archivos sin seguimiento se dejan intactos. Git no informa de ningún problema y nada recupera lo descartado.",
  atRiskOne: "Incluye sus cambios en {{path}}.",
  atRiskMany_one: "Incluye sus cambios en {{count}} archivo: {{paths}}.",
  atRiskMany_other: "Incluye sus cambios en {{count}} archivos: {{paths}}.",
  atRiskMore_one: "y {{count}} más",
  atRiskMore_other: "y {{count}} más",
  noRange: "Seleccione primero un commit en el registro",
  rootCommit: "No se puede hacer rebase desde el commit raíz",
  invalid_todo: "La lista de tareas del rebase no es válida",
  menuSquashCommits: 'Squash de commits',
  menuFixup: 'Fixup',
  menuSquashInto: 'Squash en …',
  hintCurrentBranch: 'Solo disponible en la vista de la rama actual',
  hintFiltered: 'Solo disponible con el orden predeterminado y sin filtros',
  hintTruncated: 'Cargue todo el historial antes de usar este atajo',
  hintContiguous: 'Seleccione un rango contiguo en la misma línea de primer padre',
  hintSelectTwo: 'Seleccione al menos dos commits',
  hintNoTarget: 'No hay un commit anterior en esta línea donde hacer squash',
  hintMerge: 'Los commits de fusión no se pueden combinar con estos atajos',
  hintParentMissing: 'Cargue más historial para ver el commit padre',
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const rebase_ruRU = {
  title: "Интерактивная перебаза",
  subtitle: "Коммитов для перебазы на {{upstream}}: {{count}}",
  truncated: "Перечислены только коммиты, уже загруженные в журнале. Прокрутите журнал, чтобы загрузить больше, перед началом.",
  upstream: "Вышестоящая ветка",
  action: "Действие",
  summary: "Коммит",
  pick: "Pick",
  reword: "Reword",
  edit: "Edit",
  squash: "Squash",
  fixup: "Fixup",
  drop: "Drop",
  moveUp: "Вверх",
  moveDown: "Вниз",
  dragHandle: "Перетащите для изменения порядка",
  errEmpty: "Добавьте в перебазу хотя бы один коммит",
  errNoKept: "Оставьте хотя бы один коммит",
  errLeadingSquash: "Первый коммит нельзя объединить (squash) или fixup",
  errNoPrevious: "Для squash/fixup выше нужен сохраняемый коммит",
  start: "Начать перебазу",
  started: "Перебаза начата",
  conflictNote: "Перебаза остановилась на конфликтах; разрешите их, затем продолжите через баннер.",
  pauseProgress: "шаг {{done}} из {{total}}",
  skipEditTitle: "Пропустить редактируемый коммит?",
  skipEditBody: "Вы редактируете {{hash}}. Пропуск отбрасывает все изменения, которые вы добавили в индекс, — в этом коммите или в любом другом файле, — и проигрывает остальную часть перебазы без этого редактирования. Git не сообщит о проблеме, и ничто не восстановит отброшенное.",
  skipEditBodyNoHash: "Вы редактируете коммит в этой перебазе. Пропуск отбрасывает все изменения, которые вы добавили в индекс, — в этом коммите или в любом другом файле, — и проигрывает остальную часть перебазы без этого редактирования. Git не сообщит о проблеме, и ничто не восстановит отброшенное.",
  abortEditTitle: "Прервать перебазу и потерять это редактирование?",
  abortEditBody: "Вы редактируете {{hash}}. Прерывание вернёт ветку туда, где она была до перебазы, и отбросит все незакоммиченные изменения отслеживаемых файлов — в индексе или нет. Неотслеживаемые файлы не тронут. Git не сообщит о проблеме, и ничто не восстановит отброшенное.",
  abortEditBodyNoHash: "Вы редактируете коммит в этой перебазе. Прерывание вернёт ветку туда, где она была до перебазы, и отбросит все незакоммиченные изменения отслеживаемых файлов — в индексе или нет. Неотслеживаемые файлы не тронут. Git не сообщит о проблеме, и ничто не восстановит отброшенное.",
  abortPauseTitle: "Прервать перебазу и отбросить незакоммиченные изменения?",
  abortPauseBody: "Перебаза остановилась на {{hash}}. Прерывание вернёт ветку туда, где она была до перебазы, и отбросит все незакоммиченные изменения отслеживаемых файлов — в индексе или нет. Неотслеживаемые файлы не тронут. Git не сообщит о проблеме, и ничто не восстановит отброшенное.",
  abortPauseBodyNoHash: "Эта перебаза не завершена. Прерывание вернёт ветку туда, где она была до перебазы, и отбросит все незакоммиченные изменения отслеживаемых файлов — в индексе или нет. Неотслеживаемые файлы не тронут. Git не сообщит о проблеме, и ничто не восстановит отброшенное.",
  skipRiskTitle: "Пропустить этот коммит и отбросить остальные изменения?",
  skipRiskBody: "{{hash}} будет исключён из перебазы, и пропуск также отбросит ваши другие незакоммиченные изменения отслеживаемых файлов — в индексе или нет. Неотслеживаемые файлы не тронут. Git не сообщит о проблеме, и ничто не восстановит отброшенное.",
  skipRiskBodyNoHash: "Этот коммит будет исключён из перебазы, и пропуск также отбросит ваши другие незакоммиченные изменения отслеживаемых файлов — в индексе или нет. Неотслеживаемые файлы не тронут. Git не сообщит о проблеме, и ничто не восстановит отброшенное.",
  atRiskOne: "Это затрагивает ваши изменения в {{path}}.",
  atRiskMany_one: "Это затрагивает ваши изменения в {{count}} файле: {{paths}}.",
  atRiskMany_few: "Это затрагивает ваши изменения в {{count}} файлах: {{paths}}.",
  atRiskMany_many: "Это затрагивает ваши изменения в {{count}} файлах: {{paths}}.",
  atRiskMany_other: "Это затрагивает ваши изменения в {{count}} файлах: {{paths}}.",
  atRiskMore_one: "и ещё {{count}}",
  atRiskMore_few: "и ещё {{count}}",
  atRiskMore_many: "и ещё {{count}}",
  atRiskMore_other: "и ещё {{count}}",
  noRange: "Сначала выберите коммит в журнале",
  rootCommit: "Нельзя выполнить перебазу от корневого коммита",
  invalid_todo: "Список заданий перебазы недействителен",
  menuSquashCommits: 'Объединить выбранные коммиты (Squash)',
  menuFixup: 'Fixup',
  menuSquashInto: 'Squash в …',
  hintCurrentBranch: 'Доступно только в представлении текущей ветки',
  hintFiltered: 'Доступно только при сортировке по умолчанию и без фильтров',
  hintTruncated: 'Загрузите всю историю, прежде чем использовать это действие',
  hintContiguous: 'Выберите непрерывный диапазон на одной линии первого родителя',
  hintSelectTwo: 'Выберите как минимум два коммита',
  hintNoTarget: 'На этой линии нет более старого коммита для объединения',
  hintMerge: 'Коммиты слияния нельзя объединить этими действиями',
  hintParentMissing: 'Загрузите больше истории, чтобы увидеть родительский коммит',
};
