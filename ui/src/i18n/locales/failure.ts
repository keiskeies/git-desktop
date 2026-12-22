/**
 * Screen copy for the failure dialog (DESIGN.md 2.10.4), en-US then zh-CN.
 *
 * Deliberately its own namespace rather than rows added to `error`: the dialog's
 * title, details disclosure and per-arm guidance are one screen's chrome, while
 * the `error` namespace holds keys the *engine* emits. Keeping them apart is what
 * lets `check-i18n` keep the engine contract auditable on its own.
 *
 * The action labels themselves are NOT here — they are the engine's `recovery.*`
 * keys (ui/src/i18n/engineMessages.ts), pinned by errorscan's coverage test, so a
 * button can never read differently from the verdict that produced it.
 */

export const failure_en = {
    title: 'Could not complete the operation',
    // The operation is a noun phrase (see `op` below) because the sentence needs a
    // noun: menu labels are imperative verb phrases ending in an ellipsis
    // ("Delete Branch…"), and interpolating one reads as a broken sentence.
    titleNamed: 'Could not complete {{operation}}',
    // Nominal names for the operations that have a recovery worth a dialog. The
    // caller passes one of these *keys*, not the finished string, so a language
    // switch made while the dialog is open re-titles it like the rest of the UI.
    op: {
      push: 'the push',
      pull: 'the update',
      fetch: 'the fetch',
      fetchAll: 'the fetch of all remotes',
      commit: 'the commit',
      commitAndPush: 'the commit and push',
      merge: 'the merge',
      pushTag: 'the tag push',
      // Repository creation (2.10.4 「初始化仓库」): named like the others because
      // a refusal there ("already a repository", "no permission") can reach the
      // failure dialog with a recovery worth a title.
      init: 'the repository initialization',
    },
    // 2.10.4 「显示详情」: the raw detail stays one click away rather than in the
    // user's face, because the dialog's first job is the human-readable reason.
    details: 'Show details',
    detailsHide: 'Hide details',
    detailsCopy: 'Copy details',
    detailsCopied: 'Details copied',
    detailsNotCopied: 'The details could not be copied',
    detailsEmpty: 'Git reported no additional detail for this failure',
    // 2.10.4 + 4.12.4 「诊断编号」: the request id this UI minted for the failed
    // call, which the shell logged as `request_id=` on the same dispatch — the one
    // line support greps. Label + value + its own copy verb, because the raw-detail
    // copy would carry stderr along with it.
    diagnosticId: 'Diagnostic ID',
    diagnosticIdCopy: 'Copy diagnostic ID',
    diagnosticIdCopied: 'Diagnostic ID copied',
    diagnosticIdNotCopied: 'The diagnostic ID could not be copied',
    close: 'Close',
    // The crash screen (UiCrashBoundary). Its own block rather than reuse of the
    // dialog's `title`/`reason` because it answers a different question: nothing
    // failed *for git* here, a React screen did, and the fact worth saying first is
    // that the repository on disk cannot have been touched by a renderer crash.
    // The reload line names the one thing reload actually loses (an unsaved draft
    // is the likeliest), because "safe to reload" without that caveat is a lie of
    // omission. `details`/`detailsHide` above are reused for the stack disclosure.
    crashTitle: 'This screen hit an unexpected error',
    crashSafe: 'Your repository is safe. Commits, branches and files on disk are untouched — this was the interface, not git.',
    crashReloadHint: 'Reloading reopens the app from disk. Anything this screen had not yet saved — like an unsaved commit message — is lost.',
    crashReload: 'Reload',
    crashCopy: 'Copy diagnostics',
    crashCopied: 'Diagnostics copied',
    crashNotCopied: 'The diagnostics could not be copied',
    // Confirmation for an arm the engine marked destructive
    // (`Recovery::is_destructive`), honouring 2.13.1 confirmDangerousActions. The
    // arm's own label is the confirm button, so this line has to carry the warning
    // the label cannot: what is lost, and that it cannot be undone.
    destructiveConfirm: 'This can delete files that are not committed anywhere. This cannot be undone.',
    // Rendered in place of the engine's label when no safe automatic fix exists.
    // The engine line is the whole content, so this only frames it as advice.
    noActionHint: 'Nothing in the app can fix this for you. The detail above says why.',
    // One line naming what the button will do. Kept off the button because the
    // engine owns the label, and a second longer label would have to be re-synced
    // every time the engine's wording is re-measured.
    guidance: {
      // The engine answers 「先拉取再推送」; the button must not imply the push is
      // automatic, because the retry replays only the command that failed.
      pullThenRetry: 'This integrates the remote commits first. Nothing is pushed again until you retry the operation.',
      stashThenRetry: 'This parks your uncommitted changes in a new stash entry, retries, then restores them.',
      retry: 'This runs the same operation again, unchanged.',
      retryAfterConfig: 'This writes the setting named below, then runs the same operation again.',
      opensSettings: 'This opens the page that reports your git executable and Git LFS version.',
      // Narrower than the trust banner's 「信任」 checkbox, and the line has to say so:
      // the engine's arm writes the one ownership entry git asked for, which is not
      // the same promise as executing this repository's hooks. Claiming otherwise
      // would be the one sentence that makes a security decision unreadable.
      trustRepository:
        'This records this folder’s ownership in your git settings, then runs the operation again. Hooks and other executable git configuration stay restricted.',
      // The scan is read-only, and saying so is the reason anyone clicks it on a
      // repository they already suspect is broken.
      runFsck: 'This reads the repository to see whether its objects are intact. It changes nothing.',
      // The engine's re-clone arm. The button opens a dialog and touches no bytes,
      // so this line carries the whole promise the 2.10.4 second exit rests on:
      // a fresh copy in a folder the user picks, and the damaged folder left
      // exactly as it is — never 「repair」, because a copy repairs nothing.
      cloneFromOrigin:
        'This opens the clone dialog with the remote filled in, so you can make a fresh copy in a destination you choose. Nothing in the damaged folder is modified or deleted.',
      // The engine's 「下载缺失历史」 arm. The button label cannot carry the cost (it
      // is one short imperative, pinned by errorscan's coverage test), so this line
      // does: how much may arrive, and that nothing is lost either way. The user
      // still decides, because an unbounded download is their bandwidth, not ours.
      fetchUnshallow:
        'This downloads the rest of this repository’s history from its remote. It can be a large download and may take a while, but it changes no files and rewrites no commits.',
      // The ssh host-key arm opens the fingerprint dialog (2.11): the line says
      // what the click opens and that the write it eventually performs is the
      // known_hosts entry — the one byte this flow ever writes outside the app.
      hostKey:
        'This opens the fingerprint dialog, where you can verify the key and choose to write it to known_hosts.',
      // Arms whose fix needs a lane the engine does not expose yet, or a decision
      // only the user's shell can make: state the cause, print the command, stop.
      manualOnly: 'Handle this outside the app, then run the operation again.',
    },
    // The write this dialog already performed, restated after a retry that did not
    // help. The setting and its value come from the engine's confirmation (the value
    // git reports back after the write), never from the request.
    repairValue: 'Setting written: {{ setting }} = {{ value }}',
    // 「已启用」 for a setting that was already on teaches people not to trust the
    // panel, so the no-op gets its own sentence instead of the applied one.
    repairAlreadyEffective: 'This setting was already in effect, so nothing changed.',
    // Blast radius, in words. The scope decides whether the next repository on this
    // machine is affected, and a bare 「global」 does not say that; the wording stays
    // path-free because the file git actually writes is platform-specific.
    scope: {
      repository: 'Affects this repository only.',
      global: 'Affects every repository this user account works with, not just this one.',
    },
    // The heading is a label, not a summary: the engine's own verdict sentence under
    // it already names the repository and the finding, and a heading that repeated it
    // would read as two different claims about the same scan.
    scanTitle: 'Check result',
    // A partial clone fetches objects on demand, so "cannot read this object" is
    // frequently normal here. Without this line the corrupt verdict is a false alarm
    // on a healthy shallow/partial working copy.
    scanPartialClone: 'This is a partial clone, so objects that were never downloaded are not damage.',
    // DESIGN.md 2.10.4 pairs 「运行 fsck」 with 「重新克隆」: the scan is the safe half,
    // and the pointer to the other half is only owed when there is something to repair.
    // This form is what a repository-less scan shows (no repo, so no clone lane to
    // offer); the button-adjacent form below replaces it when the follow-up exists.
    scanDamagedHint: 'Re-clone the repository from a healthy remote, then move any uncommitted work across by hand.',
    // Shown beside the re-clone button instead of the plain-text pointer above. The
    // button only makes the *copy* — moving uncommitted work out of the old folder
    // stays manual, and the user has to hear that before clicking, not after the
    // new clone lands.
    scanDamagedCanReclone: 'You can clone a fresh copy from a healthy remote below. The damaged folder is not modified; move any uncommitted work across by hand.',
    scanReport: 'Show check output',
    scanReportHide: 'Hide check output',
    scanReportCopied: 'Check output copied',
    // The history download this dialog can perform (the engine's 「下载缺失历史」 arm),
    // shown inline instead of as a toast: the user has to read 「what arrived」 next to
    // the refusal it was meant to fix. Heading is a label for the same reason
    // scanTitle is — the engine's own sentence under it already says what happened.
    downloadTitle: 'History download',
    // Two hints because the two answers lead to two different next clicks, and the
    // dialog's primary button already switched to match: saying 「run the operation
    // again」 under an *incomplete* download would point at a button that is not there.
    downloadCompleteHint: 'The history is complete now, so you can run the operation again.',
    downloadIncompleteHint: 'The history is still incomplete, so the operation would be refused for the same reason.',
    // The second half of an arm the engine refuses to auto-chain (see
    // `Recovery::FetchUnshallow`). Named like the dialog title so the pair reads as one
    // sentence: 「未能完成推送」 → 「重新执行推送」.
    retryOriginal: 'Run the operation again',
    retryOriginalNamed: 'Run {{operation}} again',
    // DESIGN.md 2.10.4's second verb for a signing refusal (「打开签名设置 / 本次不签名」).
    // A screen key rather than a `recovery.*` one on purpose: the engine has no arm for
    // this verb because the request being escaped was never sent, so the label is the
    // caller's, not the engine's. An action, not a toggle — hence 「commit without
    // signing」 here where the commit menu says 「do not sign this commit」.
    commitWithoutSigning: 'Commit without signing',
    // One manual instruction survives per arm whose fix the app cannot perform at
    // all. The config and fsck arms lost theirs when those lanes became executable:
    // a printed `git config --global` next to a repository-scoped write, or a
    // `git fsck --full` next to a connectivity-only scan, is a wrong command that the
    // user would run in preference to the button.
    steps: {
      reviewHostKey: 'Confirm the server fingerprint with its administrator first; git asks again on the next attempt.',
      discardUntracked: 'Move the untracked files out of the way, then retry.',
    },
    // A stash-then-retry whose restore conflicted: the operation succeeded but the
    // work did not come back cleanly, and the entry is still in the list (engine
    // contract). Never worded as a failure, because HEAD did move.
    restoreConflicts_one:
      'The operation ran, but restoring your changes left {{count}} file in conflict and kept the stash entry',
    restoreConflicts_other:
      'The operation ran, but restoring your changes left {{count}} files in conflict and kept the stash entry',
    // The same leg refused *before* writing anything: the tracked half of the
    // recovery never landed, so there is nothing in conflict and nothing to undo.
    // Distinct from the line above because the two leave different repositories
    // behind — one has markers to resolve, this one has work still parked in the
    // list. The stash entry is the user's only copy at this point, which is why the
    // sentence ends on where the work is rather than on what to click: the rename
    // that frees the path belongs to the stash panel's dialog, not to this toast.
    restoreBlocked_one:
      'The operation ran, but restoring your changes was refused because {{count}} file is in the way; your work is kept in the stash list',
    restoreBlocked_other:
      'The operation ran, but restoring your changes was refused because {{count}} files are in the way; your work is kept in the stash list',
  };

export const failure_zh = {
    title: '操作未能完成',
    titleNamed: '未能完成{{operation}}',
    op: {
      push: '推送',
      pull: '更新',
      fetch: '获取',
      fetchAll: '全部远程获取',
      commit: '提交',
      commitAndPush: '提交并推送',
      merge: '合并',
      pushTag: '标签推送',
      init: '仓库初始化',
    },
    details: '显示详情',
    detailsHide: '隐藏详情',
    detailsCopy: '复制详情',
    detailsCopied: '详情已复制',
    detailsNotCopied: '详情复制失败',
    detailsEmpty: 'Git 没有给出更多细节',
    // 同 en-US：诊断编号是本页为失败请求生成、shell 以 request_id= 记入日志的那一行，
    // 单独一条复制动词，避免连 stderr 一起复制。
    diagnosticId: '诊断编号',
    diagnosticIdCopy: '复制诊断编号',
    diagnosticIdCopied: '诊断编号已复制',
    diagnosticIdNotCopied: '诊断编号复制失败',
    close: '关闭',
    // 同 en-US：崩溃页与失败对话框回答的是两个问题——这里 git 操作没有失败，失败的是
    // React 界面本身，所以第一句要说清磁盘上的仓库不可能被一次渲染层崩溃碰到。
    // 重载提示点名重载真正丢掉的东西（最可能是未保存的提交信息），因为不写这句的
    // 「重载是安全的」属于隐瞒。「显示详情 / 隐藏详情」复用上面的 details/detailsHide。
    crashTitle: '当前界面遇到意外错误',
    crashSafe: '你的仓库是安全的。提交、分支和磁盘上的文件都没有被改动——出问题的是界面，不是 git。',
    crashReloadHint: '重载会从磁盘重新打开应用；本界面尚未保存的内容（比如未保存的提交信息）会丢失。',
    crashReload: '重载',
    crashCopy: '复制诊断信息',
    crashCopied: '诊断信息已复制',
    crashNotCopied: '诊断信息复制失败',
    destructiveConfirm: '这可能会删除尚未提交到任何位置的本地修改文件，且无法撤销。',
    noActionHint: '应用内无法自动修复这个问题，上面的详情说明了原因。',
    guidance: {
      pullThenRetry: '这会先合并远程提交；在你重试之前不会再次推送。',
      stashThenRetry: '这会先把未提交的改动存入一条新的贮藏记录，重试后再恢复。',
      retry: '这会原样重新执行同一操作。',
      retryAfterConfig: '这会先写入下方提到的配置项，再重新执行同一操作。',
      opensSettings: '这会打开报告 git 可执行文件与 Git LFS 版本的页面。',
      trustRepository: '这会把你对该文件夹的所有权写入你的 git 设置，然后重新执行该操作。钩子脚本与其他可执行的 git 配置仍保持受限。',
      runFsck: '这会读取仓库以判断对象是否完整，不会做任何修改。',
      // 同 en-US：按钮只打开一个对话框、一个字节都不碰，所以整份承诺由这行来背：
      // 在你选的目录里克隆一份新的，损坏的文件夹原样保留——绝不写「修复」，因为克隆不修复任何东西。
      cloneFromOrigin: '这会打开克隆对话框并填好远程地址，让你在自选的目录里克隆一份全新的副本。损坏目录中的内容不会被修改，也不会被删除。',
      // 同 en-US：按钮标签由 errorscan 覆盖测试钉住，短到装不下代价，所以代价由这行来说。
      fetchUnshallow: '这会从该远程下载本仓库剩余的历史。下载量可能很大、耗时可能较长，但不会修改任何文件，也不会重写任何提交。',
      // 同 en-US：ssh 主机密钥这一臂会打开指纹对话框（2.11）；这行说明点击会打开
      // 什么，以及它最终落笔写的是 known_hosts 条目——这条流程在应用外写的唯一字节。
      hostKey: '这会打开指纹确认对话框，你可以核对密钥并选择将其写入 known_hosts。',
      manualOnly: '请在应用外处理该问题，然后重新执行该操作。',
    },
    repairValue: '已写入配置：{{ setting }} = {{ value }}',
    repairAlreadyEffective: '该配置原本就已生效，因此没有产生任何变化。',
    scope: {
      repository: '仅影响当前仓库。',
      global: '影响此用户账户下的所有仓库，而不只是当前仓库。',
    },
    scanTitle: '检查结果',
    scanPartialClone: '这是部分克隆，未曾下载的对象不算损坏。',
    scanDamagedHint: '请从健康的远程重新克隆该仓库，再手工把未提交的改动移过去。',
    // 同 en-US：替代上面纯文字指引、与「重新克隆」按钮并排的那一行。按钮只负责克隆
    // 「一份新的副本」——把未提交改动从旧目录移出来仍是手工活，这句话必须在点击前说到。
    scanDamagedCanReclone: '你可以在下方从健康的远程克隆一份全新的副本。损坏目录不会被修改；未提交的改动请手工移过去。',
    scanReport: '显示检查输出',
    scanReportHide: '隐藏检查输出',
    scanReportCopied: '检查输出已复制',
    // 同 en-US：本对话框能执行的历史下载，结果就地显示而不是弹吐司——用户必须把
    // 「下来了什么」和它本要修好的那条拒绝放在一起读。标题只作标签，理由同 scanTitle。
    downloadTitle: '历史下载',
    downloadCompleteHint: '历史现在已经完整，你可以重新执行该操作。',
    downloadIncompleteHint: '历史仍不完整，因此该操作会因同样的原因被拒绝。',
    retryOriginal: '重新执行该操作',
    retryOriginalNamed: '重新执行{{operation}}',
    // 同 en-US：这是调用方的按钮而不是引擎的修复分支，所以放在本命名空间。措辞直接
    // 沿用 DESIGN.md 2.10.4 的「本次不签名」——用户在这条拒绝下看到的应当是设计里那句话。
    commitWithoutSigning: '本次不签名',
    steps: {
      reviewHostKey: '请先与服务器管理员确认指纹；git 会在下次尝试时再次询问。',
      discardUntracked: '请把未跟踪的文件移开，然后重试。',
    },
    restoreConflicts_one: '操作已执行，但恢复改动时 {{count}} 个文件存在冲突，贮藏记录已保留',
    restoreConflicts_other: '操作已执行，但恢复改动时 {{count}} 个文件存在冲突，贮藏记录已保留',
    // 与上一行是两个结局：这条在写入任何内容之前就被拒绝，因此没有冲突标记要处理，
    // 改动仍完整地留在贮藏列表里。结尾说明改动在哪里，而不是让用户点什么——
    // 「改名」需要贮藏面板对话框的确认，不属于这条提示。
    restoreBlocked_one: '操作已执行，但有 {{count}} 个文件挡住了恢复，恢复已被拒绝；你的改动保留在贮藏列表中',
    restoreBlocked_other: '操作已执行，但有 {{count}} 个文件挡住了恢复，恢复已被拒绝；你的改动保留在贮藏列表中',
  };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const failure_zhTW = {
  title: "操作未能完成",
  titleNamed: "未能完成{{operation}}",
  op: {
    push: "推送",
    pull: "更新",
    fetch: "獲取",
    fetchAll: "全部遠端獲取",
    commit: "提交",
    commitAndPush: "提交併推送",
    merge: "合併",
    pushTag: "標籤推送",
    init: "倉庫初始化",
  },
  details: "顯示詳情",
  detailsHide: "隱藏詳情",
  detailsCopy: "複製詳情",
  detailsCopied: "詳情已複製",
  detailsNotCopied: "詳情複製失敗",
  detailsEmpty: "Git 沒有給出更多細節",
  diagnosticId: "診斷編號",
  diagnosticIdCopy: "複製診斷編號",
  diagnosticIdCopied: "診斷編號已複製",
  diagnosticIdNotCopied: "診斷編號複製失敗",
  close: "關閉",
  crashTitle: "當前介面遇到意外錯誤",
  crashSafe: "你的倉庫是安全的。提交、分支和磁碟上的檔案都沒有被改動——出問題的是介面，不是 git。",
  crashReloadHint: "過載會從磁碟重新開啟應用；本介面尚未儲存的內容（比如未儲存的提交資訊）會丟失。",
  crashReload: "過載",
  crashCopy: "複製診斷資訊",
  crashCopied: "診斷資訊已複製",
  crashNotCopied: "診斷資訊複製失敗",
  destructiveConfirm: "這可能會刪除尚未提交到任何位置的本地修改檔案，且無法復原。",
  noActionHint: "應用內無法自動修復這個問題，上面的詳情說明了原因。",
  guidance: {
    pullThenRetry: "這會先合併遠端提交；在你重試之前不會再次推送。",
    stashThenRetry: "這會先把未提交的改動存入一條新的贮藏記錄，重試後再恢復。",
    retry: "這會原樣重新執行同一操作。",
    retryAfterConfig: "這會先寫入下方提到的配置項，再重新執行同一操作。",
    opensSettings: "這會開啟報告 git 執行檔與 Git LFS 版本的頁面。",
    trustRepository: "這會把你對該資料夾的所有權寫入你的 git 設定，然後重新執行該操作。鉤子指令碼與其他可執行的 git 配置仍保持受限。",
    runFsck: "這會讀取倉庫以判斷物件是否完整，不會做任何修改。",
    cloneFromOrigin: "這會開啟克隆對話方塊並填好遠端地址，讓你在自選的目錄裡克隆一份全新的副本。損壞目錄中的內容不會被修改，也不會被刪除。",
    fetchUnshallow: "這會從該遠端下載本倉庫剩餘的歷史。下載量可能很大、耗時可能較長，但不會修改任何檔案，也不會重寫任何提交。",
    hostKey: "這會開啟指紋確認對話方塊，你可以核對金鑰並選擇將其寫入 known_hosts。",
    manualOnly: "請在應用外處理該問題，然後重新執行該操作。",
  },
  repairValue: "已寫入配置：{{ setting }} = {{ value }}",
  repairAlreadyEffective: "該配置原本就已生效，因此沒有產生任何變化。",
  scope: {
    repository: "僅影響當前倉庫。",
    global: "影響此使用者賬戶下的所有倉庫，而不只是當前倉庫。",
  },
  scanTitle: "檢查結果",
  scanPartialClone: "這是部分克隆，未曾下載的物件不算損壞。",
  scanDamagedHint: "請從健康的遠端重新克隆該倉庫，再手工把未提交的改動移過去。",
  scanDamagedCanReclone: "你可以在下方從健康的遠端克隆一份全新的副本。損壞目錄不會被修改；未提交的改動請手工移過去。",
  scanReport: "顯示檢查輸出",
  scanReportHide: "隱藏檢查輸出",
  scanReportCopied: "檢查輸出已複製",
  downloadTitle: "歷史下載",
  downloadCompleteHint: "歷史現在已經完整，你可以重新執行該操作。",
  downloadIncompleteHint: "歷史仍不完整，因此該操作會因同樣的原因被拒絕。",
  retryOriginal: "重新執行該操作",
  retryOriginalNamed: "重新執行{{operation}}",
  commitWithoutSigning: "本次不簽名",
  steps: {
    reviewHostKey: "請先與伺服器管理員確認指紋；git 會在下次嘗試時再次詢問。",
    discardUntracked: "請把未跟蹤的檔案移開，然後重試。",
  },
  restoreConflicts_other: "操作已執行，但恢復改動時 {{count}} 個檔案存在衝突，贮藏記錄已保留",
  restoreBlocked_other: "操作已執行，但有 {{count}} 個檔案擋住了恢復，恢復已被拒絕；你的改動保留在贮藏列表中",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const failure_jaJP = {
  title: "操作を完了できませんでした",
  titleNamed: "{{operation}}を完了できませんでした",
  op: {
    push: "プッシュ",
    pull: "更新",
    fetch: "フェッチ",
    fetchAll: "全リモートのフェッチ",
    commit: "コミット",
    commitAndPush: "コミットとプッシュ",
    merge: "マージ",
    pushTag: "タグのプッシュ",
    init: "リポジトリの初期化",
  },
  details: "詳細を表示",
  detailsHide: "詳細を隠す",
  detailsCopy: "詳細をコピー",
  detailsCopied: "詳細をコピーしました",
  detailsNotCopied: "詳細をコピーできませんでした",
  detailsEmpty: "git はこの失敗について追加の詳細を報告していません",
  diagnosticId: "診断 ID",
  diagnosticIdCopy: "診断 ID をコピー",
  diagnosticIdCopied: "診断 ID をコピーしました",
  diagnosticIdNotCopied: "診断 ID をコピーできませんでした",
  close: "閉じる",
  crashTitle: "この画面で予期しないエラーが発生しました",
  crashSafe: "リポジトリは無事です。コミット、ブランチ、ディスク上のファイルには触れていません——問題は git ではなくインターフェースでした。",
  crashReloadHint: "リロードするとアプリをディスクから開き直します。この画面がまだ保存していなかったもの——未保存のコミットメッセージなど——は失われます。",
  crashReload: "リロード",
  crashCopy: "診断情報をコピー",
  crashCopied: "診断情報をコピーしました",
  crashNotCopied: "診断情報をコピーできませんでした",
  destructiveConfirm: "これはどこにもコミットされていないファイルを削除する可能性があります。これは元に戻せません。",
  noActionHint: "このアプリにこれを修復できるものはありません。上の詳細が理由を伝えています。",
  guidance: {
    pullThenRetry: "最初にリモートのコミットを取り込みます。操作を再試行するまで何もプッシュし直しません。",
    stashThenRetry: "未コミットの変更を新しいスタッシュ エントリに退避し、再試行し、復元します。",
    retry: "同じ操作を変更なしでもう一度実行します。",
    retryAfterConfig: "下に名前の挙がっている設定を書き込んでから、同じ操作をもう一度実行します。",
    opensSettings: "git 実行ファイルと Git LFS のバージョンを報告するページを開きます。",
    trustRepository: "このフォルダーの所有権を git 設定に記録し、操作を再実行します。Hooks とその他の実行可能な git 設定は制限されたままです。",
    runFsck: "リポジトリを読み取ってオブジェクトが無事か確認します。何も変更しません。",
    cloneFromOrigin: "リモートを入力済みのクローン ダイアログを開くため、自分で選んだ保存先に新コピーを作れます。破損フォルダーの内容は変更も削除もされません。",
    fetchUnshallow: "このリポジトリの履歴の残り全部をリモートからダウンロードします。大きなダウンロードになり時間がかかることがありますが、ファイルを変えずコミットの書き換えもしません。",
    hostKey: "指紋ダイアログを開きます。そこでキーを検証し、known_hosts に書き込むかを選べます。",
    manualOnly: "これをアプリの外で処理してから、操作を再実行してください。",
  },
  repairValue: "書き込む設定: {{ setting }} = {{ value }}",
  repairAlreadyEffective: "この設定はすでに有効だったため、何も変わりませんでした。",
  scope: {
    repository: "このリポジトリにのみ影響します。",
    global: "このリポジトリだけでなく、このユーザー アカウントが扱うすべてのリポジトリに影響します。",
  },
  scanTitle: "チェック結果",
  scanPartialClone: "これは部分クローンのため、一度もダウンロードされなかったオブジェクトは破損ではありません。",
  scanDamagedHint: "リポジトリを健全なリモートから再クローンし、未コミットの作業があれば手で移してください。",
  scanDamagedCanReclone: "下に健全なリモートからの新コピーのクローンがあります。破損フォルダーは変更されないため、未コミットの作業があれば手で移してください。",
  scanReport: "チェック出力を表示",
  scanReportHide: "チェック出力を隠す",
  scanReportCopied: "チェック出力をコピーしました",
  downloadTitle: "履歴のダウンロード",
  downloadCompleteHint: "履歴は完全に揃ったため、操作を再実行できます。",
  downloadIncompleteHint: "履歴は依然不完全なため、操作は同じ理由で拒否されます。",
  retryOriginal: "操作をもう一度実行",
  retryOriginalNamed: "{{operation}}をもう一度実行",
  commitWithoutSigning: "署名なしでコミット",
  steps: {
    reviewHostKey: "まずサーバー管理者と指紋を確認してください。次の実行時に git が再び尋ねます。",
    discardUntracked: "未追跡ファイルをどかしてから再試行してください。",
  },
  restoreConflicts_other: "操作は実行されましたが、変更の復元で {{count}} 個のファイルが競合し、スタッシュ エントリは保持されました",
  restoreBlocked_other: "操作は実行されましたが、{{count}} 個のファイルがじゃまをしているため変更の復元は拒否され、作業はスタッシュ一覧に残っています",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const failure_koKR = {
  title: "작업을 완료할 수 없습니다",
  titleNamed: "{{operation}}을(를) 완료할 수 없습니다",
  op: {
    push: "푸시",
    pull: "업데이트",
    fetch: "페치",
    fetchAll: "모든 원격 페치",
    commit: "커밋",
    commitAndPush: "커밋 및 푸시",
    merge: "병합",
    pushTag: "태그 푸시",
    init: "저장소 초기화",
  },
  details: "자세히 표시",
  detailsHide: "자세히 숨기기",
  detailsCopy: "자세히 복사",
  detailsCopied: "자세 정보를 복사했습니다",
  detailsNotCopied: "자세 정보를 복사할 수 없습니다",
  detailsEmpty: "Git이 이 실패에 대해 추가 세부 내용을 보고하지 않았습니다",
  diagnosticId: "진단 ID",
  diagnosticIdCopy: "진단 ID 복사",
  diagnosticIdCopied: "진단 ID를 복사했습니다",
  diagnosticIdNotCopied: "진단 ID를 복사할 수 없습니다",
  close: "닫기",
  crashTitle: "이 화면에서 예상치 못한 오류가 발생했습니다",
  crashSafe: "저장소는 안전합니다. 디스크의 커밋, 브랜치, 파일은 그대로입니다 — 문제는 git이 아니라 인터페이스였습니다.",
  crashReloadHint: "다시 불러오면 앱을 디스크에서 다시 엽니다. 이 화면이 아직 저장하지 않은 것 — 저장되지 않은 커밋 메시지 같은 — 은 사라집니다.",
  crashReload: "다시 불러오기",
  crashCopy: "진단 정보 복사",
  crashCopied: "진단 정보를 복사했습니다",
  crashNotCopied: "진단 정보를 복사할 수 없습니다",
  destructiveConfirm: "어디에도 커밋되지 않은 파일을 삭제할 수 있습니다. 되돌릴 수 없습니다.",
  noActionHint: "앱에서는 이것을 고칠 수 있는 것이 없습니다. 위의 세부 내용이 이유를 말합니다.",
  guidance: {
    pullThenRetry: "먼저 원격 커밋을 통합합니다. 작업을 다시 실행하기 전에는 아무것도 푸시하지 않습니다.",
    stashThenRetry: "미커밋 변경을 새 스태시 항목에 따로 보관하고, 재시도한 뒤 복원합니다.",
    retry: "같은 작업을 변경 없이 다시 실행합니다.",
    retryAfterConfig: "아래에 이름이 적힌 설정을 쓴 뒤 같은 작업을 다시 실행합니다.",
    opensSettings: "git 실행 파일과 Git LFS 버전을 보고하는 페이지를 엽니다.",
    trustRepository: "이 폴더의 소유권을 git 설정에 기록한 뒤 작업을 다시 실행합니다. hook 등 실행 가능한 git 구성은 계속 제한됩니다.",
    runFsck: "저장소를 읽어 개체가 온전한지 확인합니다. 아무것도 변경하지 않습니다.",
    cloneFromOrigin: "원격이 채워진 클론 대화상자를 열어 선택한 대상에 새 사본을 만들 수 있게 합니다. 손상된 폴더는 수정하거나 삭제하지 않습니다.",
    fetchUnshallow: "원격에서 이 저장소 이력의 나머지를 다운로드합니다. 대용량일 수 있고 시간이 걸리지만, 파일을 변경하거나 커밋을 다시 쓰지 않습니다.",
    hostKey: "지문 대화상자를 열어 키를 확인하고 known_hosts에 쓸지 선택할 수 있게 합니다.",
    manualOnly: "앱 밖에서 처리한 뒤 작업을 다시 실행하십시오.",
  },
  repairValue: "쓴 설정: {{ setting }} = {{ value }}",
  repairAlreadyEffective: "이 설정은 이미 적용 중이어서 아무것도 변경되지 않았습니다.",
  scope: {
    repository: "이 저장소에만 영향을 줍니다.",
    global: "이 사용자 계정이 다루는 모든 저장소에 영향을 주며, 이 저장소만이 아닙니다.",
  },
  scanTitle: "확인 결과",
  scanPartialClone: "부분 클론이므로 한 번도 다운로드되지 않은 개체는 손상이 아닙니다.",
  scanDamagedHint: "건강한 원격에서 저장소를 다시 클론한 뒤, 미커밋 작업이 있으면 손으로 옮겨십시오.",
  scanDamagedCanReclone: "아래에서 건강한 원격에서 새 사본을 클론할 수 있습니다. 손상된 폴더는 수정하지 않으며, 미커밋 작업이 있으면 손으로 옮겨십시오.",
  scanReport: "확인 출력 표시",
  scanReportHide: "확인 출력 숨기기",
  scanReportCopied: "확인 출력을 복사했습니다",
  downloadTitle: "이력 다운로드",
  downloadCompleteHint: "이제 이력이 완전하므로 작업을 다시 실행할 수 있습니다.",
  downloadIncompleteHint: "이력이 아직 불완전하여 같은 이유로 작업이 거부될 것입니다.",
  retryOriginal: "작업 다시 실행",
  retryOriginalNamed: "{{operation}} 다시 실행",
  commitWithoutSigning: "서명 없이 커밋",
  steps: {
    reviewHostKey: "먼저 서버 관리자와 서버 지문을 확인하십시오; git이 다음 시도에서 다시 묻습니다.",
    discardUntracked: "추적되지 않은 파일을 옆으로 치운 뒤 다시 시도하십시오.",
  },
  restoreConflicts_other: "작업은 실행되었지만 변경을 복원하는 과정에서 파일 {{count}}개가 충돌 상태로 남았고 스태시 항목은 유지되었습니다",
  restoreBlocked_other: "작업은 실행되었지만 파일 {{count}}개가 장애가 되어 변경 복원이 거부되었습니다; 작업은 스태시 목록에 보관되어 있습니다",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const failure_deDE = {
  title: "Der Vorgang konnte nicht abgeschlossen werden",
  titleNamed: "{{operation}} konnte nicht abgeschlossen werden",
  op: {
    push: "den Push",
    pull: "das Update",
    fetch: "den Fetch",
    fetchAll: "den Fetch aller Remotes",
    commit: "den Commit",
    commitAndPush: "das Committen und Pushen",
    merge: "den Merge",
    pushTag: "den Tag-Push",
    init: "die Repository-Initialisierung",
  },
  details: "Details anzeigen",
  detailsHide: "Details ausblenden",
  detailsCopy: "Details kopieren",
  detailsCopied: "Details kopiert",
  detailsNotCopied: "Die Details konnten nicht kopiert werden",
  detailsEmpty: "Git meldete kein zusätzliches Detail zu diesem Fehler",
  diagnosticId: "Diagnose-ID",
  diagnosticIdCopy: "Diagnose-ID kopieren",
  diagnosticIdCopied: "Diagnose-ID kopiert",
  diagnosticIdNotCopied: "Die Diagnose-ID konnte nicht kopiert werden",
  close: "Schließen",
  crashTitle: "Dieser Bildschirm traf auf einen unerwarteten Fehler",
  crashSafe: "Ihr Repository ist sicher. Commits, Branches und Dateien auf der Platte sind unangetastet – das war die Oberfläche, nicht git.",
  crashReloadHint: "Neu laden öffnet die App von der Platte neu. Alles, was dieser Bildschirm noch nicht speicherte – wie eine nicht gespeicherte Commit-Message –, geht verloren.",
  crashReload: "Neu laden",
  crashCopy: "Diagnose kopieren",
  crashCopied: "Diagnose kopiert",
  crashNotCopied: "Die Diagnose konnte nicht kopiert werden",
  destructiveConfirm: "Dadurch können Dateien gelöscht werden, die nirgends committet sind. Das kann nicht rückgängig gemacht werden.",
  noActionHint: "Nichts in der App kann das für Sie beheben. Das Detail oben sagt warum.",
  guidance: {
    pullThenRetry: "Das integriert zuerst die Remote-Commits. Nichts wird erneut gepusht, bis Sie den Vorgang wiederholen.",
    stashThenRetry: "Das parkt Ihre nicht committeten Änderungen in einem neuen Stash-Eintrag, versucht es erneut und stellt sie dann wieder her.",
    retry: "Das führt denselben Vorgang erneut aus, unverändert.",
    retryAfterConfig: "Das schreibt die unten genannte Einstellung und führt dann denselben Vorgang erneut aus.",
    opensSettings: "Das öffnet die Seite, die Ihr git-Programm und Ihre Git-LFS-Version meldet.",
    trustRepository: "Das zeichnet die Eigentümerschaft dieses Ordners in Ihren git-Einstellungen auf und führt den Vorgang dann erneut aus. Hooks und andere ausführbare git-Konfiguration bleiben eingeschränkt.",
    runFsck: "Das liest das Repository, um zu sehen, ob seine Objekte intakt sind. Es ändert nichts.",
    cloneFromOrigin: "Das öffnet den Klon-Dialog mit ausgefülltem Remote, damit Sie in einem Ziel Ihrer Wahl eine frische Kopie anlegen. Im beschädigten Ordner wird nichts geändert oder gelöscht.",
    fetchUnshallow: "Das lädt den Rest der Geschichte dieses Repositories von seinem Remote herunter. Das kann ein großer Download sein und eine Weile dauern, aber es ändert keine Dateien und schreibt keine Commits um.",
    hostKey: "Das öffnet den Fingerabdruck-Dialog, wo Sie den Schlüssel prüfen und wählen können, ihn in known_hosts zu schreiben.",
    manualOnly: "Erledigen Sie das außerhalb der App und führen Sie den Vorgang dann erneut aus.",
  },
  repairValue: "Geschriebene Einstellung: {{ setting }} = {{ value }}",
  repairAlreadyEffective: "Diese Einstellung war bereits wirksam, daher änderte sich nichts",
  scope: {
    repository: "Betrifft nur dieses Repository.",
    global: "Betrifft jedes Repository, mit dem dieses Benutzerkonto arbeitet, nicht nur dieses.",
  },
  scanTitle: "Prüfergebnis",
  scanPartialClone: "Dies ist ein partielles Klon, dahersind Objekte, die nie heruntergeladen wurden, kein Schaden.",
  scanDamagedHint: "Klonen Sie das Repository von einem gesunden Remote neu und übertragen Sie nicht committete Arbeit von Hand hinüber.",
  scanDamagedCanReclone: "Sie können unten eine frische Kopie von einem gesunden Remote klonen. Der beschädigte Ordner wird nicht geändert; übertragen Sie nicht committete Arbeit von Hand hinüber.",
  scanReport: "Prüfausgabe anzeigen",
  scanReportHide: "Prüfausgabe ausblenden",
  scanReportCopied: "Prüfausgabe kopiert",
  downloadTitle: "Geschichts-Download",
  downloadCompleteHint: "Die Geschichte ist jetzt vollständig, daher können Sie den Vorgang erneut ausführen.",
  downloadIncompleteHint: "Die Geschichte ist weiterhin unvollständig, daher würde der Vorgang aus demselben Grund abgelehnt.",
  retryOriginal: "Den Vorgang erneut ausführen",
  retryOriginalNamed: "{{operation}} erneut ausführen",
  commitWithoutSigning: "Ohne Signierung committen",
  steps: {
    reviewHostKey: "Bestätigen Sie den Server-Fingerabdruck zuerst mit seinem Administrator; git fragt beim nächsten Versuch erneut.",
    discardUntracked: "Räumen Sie die unverfolgten Dateien beiseite und versuchen Sie es dann erneut.",
  },
  restoreConflicts_one: "Der Vorgang lief, aber das Wiederherstellen Ihrer Änderungen ließ {{count}} Datei im Konflikt und behielt den Stash-Eintrag",
  restoreConflicts_other: "Der Vorgang lief, aber das Wiederherstellen Ihrer Änderungen ließ {{count}} Dateien im Konflikt und behielt den Stash-Eintrag",
  restoreBlocked_one: "Der Vorgang lief, aber das Wiederherstellen Ihrer Änderungen wurde abgelehnt, weil {{count}} Datei im Weg steht; Ihre Arbeit bleibt in der Stash-Liste",
  restoreBlocked_other: "Der Vorgang lief, aber das Wiederherstellen Ihrer Änderungen wurde abgelehnt, weil {{count}} Dateien im Weg stehen; Ihre Arbeit bleibt in der Stash-Liste",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const failure_frFR = {
  title: "Impossible de terminer l'opération",
  titleNamed: "Impossible de terminer {{operation}}",
  op: {
    push: "la poussée",
    pull: "la mise à jour",
    fetch: "la récupération",
    fetchAll: "la récupération de tous les remotes",
    commit: "le commit",
    commitAndPush: "le commit et la poussée",
    merge: "la fusion",
    pushTag: "la poussée du tag",
    init: "l'initialisation du dépôt",
  },
  details: "Afficher les détails",
  detailsHide: "Masquer les détails",
  detailsCopy: "Copier les détails",
  detailsCopied: "Détails copiés",
  detailsNotCopied: "Les détails n'ont pas pu être copiés",
  detailsEmpty: "Git n'a signalé aucun détail supplémentaire pour cet échec",
  diagnosticId: "Identifiant de diagnostic",
  diagnosticIdCopy: "Copier l'identifiant de diagnostic",
  diagnosticIdCopied: "Identifiant de diagnostic copié",
  diagnosticIdNotCopied: "L'identifiant de diagnostic n'a pas pu être copié",
  close: "Fermer",
  crashTitle: "Cet écran a rencontré une erreur inattendue",
  crashSafe: "Votre dépôt est sain. Commits, branches et fichiers sur disque sont intacts — c'était l'interface, pas git.",
  crashReloadHint: "Recharger rouvre l'application depuis le disque. Tout ce que cet écran n'avait pas encore enregistré — comme un message de commit non enregistré — est perdu.",
  crashReload: "Recharger",
  crashCopy: "Copier le diagnostic",
  crashCopied: "Diagnostic copié",
  crashNotCopied: "Le diagnostic n'a pas pu être copié",
  destructiveConfirm: "Cela peut supprimer des fichiers qui ne sont validés nulle part. Cela ne peut pas être annulé.",
  noActionHint: "Rien dans l'application ne peut réparer cela pour vous. Le détail ci-dessus dit pourquoi.",
  guidance: {
    pullThenRetry: "Cela intègre d'abord les commits du remote. Rien n'est repoussé tant que vous ne relancez pas l'opération.",
    stashThenRetry: "Cela met vos modifications non validées dans une nouvelle entrée de stash, réessaie, puis les restaure.",
    retry: "Cela relance la même opération, inchangée.",
    retryAfterConfig: "Cela écrit le réglage nommé ci-dessous, puis relance la même opération.",
    opensSettings: "Cela ouvre la page qui signale votre exécutable git et votre version de Git LFS.",
    trustRepository: "Cela enregistre la propriété de ce dossier dans vos réglages git, puis relance l'opération. Les hooks et autre configuration git exécutable restent restreints.",
    runFsck: "Cela lit le dépôt pour voir si ses objets sont intacts. Ne change rien.",
    cloneFromOrigin: "Cela ouvre la boîte de clone avec le remote prérempli, pour que vous puissiez créer une copie neuve dans une destination de votre choix. Rien dans le dossier endommagé n'est modifié ni supprimé.",
    fetchUnshallow: "Cela télécharge le reste de l'historique de ce dépôt depuis son remote. Cela peut être un gros téléchargement et prendre un moment, mais ne change aucun fichier et ne réécrit aucun commit.",
    hostKey: "Cela ouvre la boîte de l'empreinte, où vous pouvez vérifier la clé et choisir de l'écrire dans known_hosts.",
    manualOnly: "Traitez cela hors de l'application, puis relancez l'opération.",
  },
  repairValue: "Réglage écrit : {{ setting }} = {{ value }}",
  repairAlreadyEffective: "Ce réglage était déjà en vigueur ; rien n'a donc changé.",
  scope: {
    repository: "Affecte ce dépôt uniquement.",
    global: "Affecte tous les dépôts avec lesquels ce compte utilisateur travaille, pas seulement celui-ci.",
  },
  scanTitle: "Résultat du contrôle",
  scanPartialClone: "C'est un clone partiel ; les objets jamais téléchargés ne sont donc pas des dommages.",
  scanDamagedHint: "Re-cloner le dépôt depuis un remote sain, puis déplacer à la main tout travail non validé.",
  scanDamagedCanReclone: "Vous pouvez cloner une copie neuve depuis un remote sain ci-dessous. Le dossier endommagé n'est pas modifié ; déplacez à la main tout travail non validé.",
  scanReport: "Afficher la sortie du contrôle",
  scanReportHide: "Masquer la sortie du contrôle",
  scanReportCopied: "Sortie du contrôle copiée",
  downloadTitle: "Téléchargement de l'historique",
  downloadCompleteHint: "L'historique est complet maintenant ; vous pouvez relancer l'opération.",
  downloadIncompleteHint: "L'historique est encore incomplet ; l'opération serait donc refusée pour la même raison.",
  retryOriginal: "Relancer l'opération",
  retryOriginalNamed: "Relancer {{operation}}",
  commitWithoutSigning: "Valider sans signer",
  steps: {
    reviewHostKey: "Confirmez d'abord l'empreinte du serveur avec son administrateur ; git redemande à la tentative suivante.",
    discardUntracked: "Déplacez les fichiers non suivis hors du chemin, puis réessayez.",
  },
  restoreConflicts_one: "L'opération s'est exécutée, mais la restauration de vos modifications a laissé {{count}} fichier en conflit et a gardé l'entrée de stash",
  restoreConflicts_other: "L'opération s'est exécutée, mais la restauration de vos modifications a laissé {{count}} fichiers en conflit et a gardé l'entrée de stash",
  restoreBlocked_one: "L'opération s'est exécutée, mais la restauration de vos modifications a été refusée car {{count}} fichier est en travers ; votre travail est gardé dans la liste des stash",
  restoreBlocked_other: "L'opération s'est exécutée, mais la restauration de vos modifications a été refusée car {{count}} fichiers sont en travers ; votre travail est gardé dans la liste des stash",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const failure_esES = {
  title: "No se pudo completar la operación",
  titleNamed: "No se pudo completar {{operation}}",
  op: {
    push: "el envío",
    pull: "la actualización",
    fetch: "la extracción",
    fetchAll: "la extracción de todos los remotos",
    commit: "el commit",
    commitAndPush: "el commit y envío",
    merge: "la fusión",
    pushTag: "el envío de la etiqueta",
    init: "la inicialización del repositorio",
  },
  details: "Mostrar detalles",
  detailsHide: "Ocultar detalles",
  detailsCopy: "Copiar detalles",
  detailsCopied: "Detalles copiados",
  detailsNotCopied: "Los detalles no pudieron copiarse",
  detailsEmpty: "Git no informó de detalles adicionales para este fallo",
  diagnosticId: "ID de diagnóstico",
  diagnosticIdCopy: "Copiar ID de diagnóstico",
  diagnosticIdCopied: "ID de diagnóstico copiado",
  diagnosticIdNotCopied: "El ID de diagnóstico no pudo copiarse",
  close: "Cerrar",
  crashTitle: "Esta pantalla encontró un error inesperado",
  crashSafe: "Su repositorio está a salvo. Los commits, ramas y archivos del disco no se tocaron — fue la interfaz, no git.",
  crashReloadHint: "Volver a cargar reabre la aplicación desde el disco. Todo lo que esta pantalla aún no había guardado —como un mensaje de commit sin guardar— se pierde.",
  crashReload: "Volver a cargar",
  crashCopy: "Copiar diagnóstico",
  crashCopied: "Diagnóstico copiado",
  crashNotCopied: "El diagnóstico no pudo copiarse",
  destructiveConfirm: "Esto puede eliminar archivos que no están confirmados en ningún sitio. Esto no puede deshacerse.",
  noActionHint: "Nada en la aplicación puede resolver esto por usted. El detalle de arriba dice por qué.",
  guidance: {
    pullThenRetry: "Esto integra primero los commits remotos. No se envía nada de nuevo hasta que vuelva a intentarlo.",
    stashThenRetry: "Esto aparca sus cambios sin confirmar en una entrada nueva de stash, reintenta y luego los restaura.",
    retry: "Esto ejecuta otra vez la misma operación, sin cambios.",
    retryAfterConfig: "Esto escribe el ajuste nombrado abajo y luego ejecuta otra vez la misma operación.",
    opensSettings: "Esto abre la página que informa de su ejecutable de git y su versión de Git LFS.",
    trustRepository: "Esto registra la propiedad de esta carpeta en sus ajustes de git y luego ejecuta la operación de nuevo. Los hooks y otra configuración ejecutable de git siguen restringidos.",
    runFsck: "Esto lee el repositorio para ver si sus objetos están intactos. No cambia nada.",
    cloneFromOrigin: "Esto abre el diálogo de clonación con el remoto rellenado, para que pueda hacer una copia nueva en un destino que usted elija. No se modifica ni elimina nada de la carpeta dañada.",
    fetchUnshallow: "Esto descarga el resto del historial de este repositorio desde su remoto. Puede ser una descarga grande y tardar, pero no cambia archivos ni reescribe commits.",
    hostKey: "Esto abre el diálogo de huella digital, donde puede verificar la clave y elegir escribirla en known_hosts.",
    manualOnly: "Resuelva esto fuera de la aplicación y vuelva a ejecutar la operación.",
  },
  repairValue: "Ajuste escrito: {{ setting }} = {{ value }}",
  repairAlreadyEffective: "Este ajuste ya estaba en vigor, por lo que no cambió nada.",
  scope: {
    repository: "Afecta solo a este repositorio.",
    global: "Afecta a todos los repositorios con los que trabaje esta cuenta de usuario, no solo a este.",
  },
  scanTitle: "Resultado de la comprobación",
  scanPartialClone: "Esto es un clone parcial, por lo que los objetos que nunca se descargaron no son daños.",
  scanDamagedHint: "Vuelva a clonar el repositorio desde un remoto sano y luego mueva a mano cualquier trabajo sin confirmar.",
  scanDamagedCanReclone: "Puede clonar abajo una copia nueva desde un remoto sano. La carpeta dañada no se modifica; mueva a mano cualquier trabajo sin confirmar.",
  scanReport: "Mostrar la salida de la comprobación",
  scanReportHide: "Ocultar la salida de la comprobación",
  scanReportCopied: "Salida de la comprobación copiada",
  downloadTitle: "Descarga del historial",
  downloadCompleteHint: "El historial ya está completo, por lo que puede ejecutar la operación de nuevo.",
  downloadIncompleteHint: "El historial sigue incompleto, por lo que la operación se rechazaría por el mismo motivo.",
  retryOriginal: "Ejecutar la operación de nuevo",
  retryOriginalNamed: "Ejecutar {{operation}} de nuevo",
  commitWithoutSigning: "Confirmar sin firmar",
  steps: {
    reviewHostKey: "Confirme primero la huella digital del servidor con su administrador; git volverá a preguntar en el próximo intento.",
    discardUntracked: "Saque de en medio los archivos sin seguimiento y vuelva a intentarlo.",
  },
  restoreConflicts_one: "La operación se ejecutó, pero restaurar sus cambios dejó {{count}} archivo en conflicto y conservó la entrada de stash",
  restoreConflicts_other: "La operación se ejecutó, pero restaurar sus cambios dejó {{count}} archivos en conflicto y conservó la entrada de stash",
  restoreBlocked_one: "La operación se ejecutó, pero se rechazó restaurar sus cambios porque {{count}} archivo estorba el paso; su trabajo queda guardado en la lista de stash",
  restoreBlocked_other: "La operación se ejecutó, pero se rechazó restaurar sus cambios porque {{count}} archivos estorban el paso; su trabajo queda guardado en la lista de stash",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const failure_ruRU = {
  title: "Не удалось завершить операцию",
  titleNamed: "Не удалось завершить: {{operation}}",
  op: {
    push: "отправку",
    pull: "обновление",
    fetch: "получение",
    fetchAll: "получение со всех удалённых репозиториев",
    commit: "коммит",
    commitAndPush: "коммит и отправку",
    merge: "слияние",
    pushTag: "отправку тега",
    init: "инициализацию репозитория",
  },
  details: "Показать подробности",
  detailsHide: "Скрыть подробности",
  detailsCopy: "Копировать подробности",
  detailsCopied: "Подробности скопированы",
  detailsNotCopied: "Подробности не удалось скопировать",
  detailsEmpty: "Git не сообщил дополнительных подробностей об этом сбое",
  diagnosticId: "Идентификатор диагностики",
  diagnosticIdCopy: "Копировать идентификатор диагностики",
  diagnosticIdCopied: "Идентификатор диагностики скопирован",
  diagnosticIdNotCopied: "Идентификатор диагностики не удалось скопировать",
  close: "Закрыть",
  crashTitle: "На этом экране произошла непредвиденная ошибка",
  crashSafe: "Вашему репозиторию ничего не угрожает. Коммиты, ветки и файлы на диске не тронуты — проблема в интерфейсе, а не в git.",
  crashReloadHint: "Перезагрузка повторно откроет приложение с диска. Всё, что этот экран ещё не сохранил — например несохранённое сообщение коммита — будет потеряно.",
  crashReload: "Перезагрузить",
  crashCopy: "Копировать диагностические данные",
  crashCopied: "Диагностические данные скопированы",
  crashNotCopied: "Диагностические данные не удалось скопировать",
  destructiveConfirm: "Это может удалить файлы, которые нигде не закоммичены. Это нельзя отменить.",
  noActionHint: "Ничто в приложении не может исправить это за вас. Причина указана в подробностях выше.",
  guidance: {
    pullThenRetry: "Сначала будут интегрированы удалённые коммиты. Повторная отправка не выполнится, пока вы не повторите операцию.",
    stashThenRetry: "Ваши незакоммиченные изменения будут помещены в новую запись stash, операция повторится, затем изменения вернутся.",
    retry: "Та же операция будет выполнена заново без изменений.",
    retryAfterConfig: "Будет записан указанный ниже параметр, затем та же операция выполнится заново.",
    opensSettings: "Откроется страница, показывающая ваш исполняемый файл git и версию Git LFS.",
    trustRepository: "Владение этой папкой будет записано в ваших настройках git, затем операция выполнится заново. Hooks и другая исполняемая конфигурация git останутся ограничены.",
    runFsck: "Репозиторий будет прочитан, чтобы проверить целостность его объектов. Ничего не изменяется.",
    cloneFromOrigin: "Откроется диалог клонирования с заполненным удалённым репозиторием, чтобы вы создали свежую копию в выбранной вами папке. Ничего в повреждённой папке не изменяется и не удаляется.",
    fetchUnshallow: "Остальная история этого репозитория будет загружена с его удалённого репозитория. Загрузка может быть большой и занять время, но ни один файл не будет изменён и ни один коммит не будет переписан.",
    hostKey: "Откроется диалог отпечатка, где можно проверить ключ и выбрать запись его в known_hosts.",
    manualOnly: "Обработайте это вне приложения, затем выполните операцию заново.",
  },
  repairValue: "Записан параметр: {{ setting }} = {{ value }}",
  repairAlreadyEffective: "Этот параметр уже действовал, поэтому ничего не изменилось.",
  scope: {
    repository: "Действует только на этот репозиторий.",
    global: "Действует на все репозитории этого пользователя, а не только на этот.",
  },
  scanTitle: "Результат проверки",
  scanPartialClone: "Это частичное клонирование, поэтому объекты, которые никогда не загружались, — не повреждение.",
  scanDamagedHint: "Склонируйте репозиторий со здорового удалённого репозитория, затем перенесите незакоммиченную работу вручную.",
  scanDamagedCanReclone: "Ниже можно клонировать свежую копию со здорового удалённого репозитория. Повреждённая папка не изменяется; незакоммиченную работу перенесите вручную.",
  scanReport: "Показать вывод проверки",
  scanReportHide: "Скрыть вывод проверки",
  scanReportCopied: "Вывод проверки скопирован",
  downloadTitle: "Загрузка истории",
  downloadCompleteHint: "История теперь полная, поэтому операцию можно выполнить заново.",
  downloadIncompleteHint: "История всё ещё неполная, поэтому операция будет отклонена по той же причине.",
  retryOriginal: "Выполнить операцию заново",
  retryOriginalNamed: "Выполнить {{operation}} заново",
  commitWithoutSigning: "Коммит без подписи",
  steps: {
    reviewHostKey: "Сначала подтвердите отпечаток сервера у его администратора; git спросит снова при следующей попытке.",
    discardUntracked: "Уберите неотслеживаемые файлы с дороги, затем повторите попытку.",
  },
  restoreConflicts_one: "Операция выполнена, но восстановление изменений оставило {{count}} файл в конфликте, и запись stash сохранена",
  restoreConflicts_few: "Операция выполнена, но восстановление изменений оставило {{count}} файла в конфликте, и запись stash сохранена",
  restoreConflicts_many: "Операция выполнена, но восстановление изменений оставило {{count}} файлов в конфликте, и запись stash сохранена",
  restoreConflicts_other: "Операция выполнена, но восстановление изменений оставило {{count}} файлов в конфликте, и запись stash сохранена",
  restoreBlocked_one: "Операция выполнена, но восстановление изменений отклонено, потому что мешает {{count}} файл; ваша работа сохранена в списке stash",
  restoreBlocked_few: "Операция выполнена, но восстановление изменений отклонено, потому что мешают {{count}} файла; ваша работа сохранена в списке stash",
  restoreBlocked_many: "Операция выполнена, но восстановление изменений отклонено, потому что мешают {{count}} файлов; ваша работа сохранена в списке stash",
  restoreBlocked_other: "Операция выполнена, но восстановление изменений отклонено, потому что мешают {{count}} файлов; ваша работа сохранена в списке stash",
};
