/**
 * Copy for the `checkout` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const checkout_en = {
        blocked: {
          title: 'Switch to {{name}}?',
          intro: 'This branch cannot be checked out without touching local work. Nothing has changed yet.',
          pathsLabel_one: '{{count}} file is in the way',
          pathsLabel_other: '{{count}} files are in the way',
          reasonLocal: 'Local changes',
          reasonUntracked: 'Untracked',
          reasonStagedRemoval: 'Staged removal',
          morePaths_one: 'and {{count}} more file',
          morePaths_other: 'and {{count}} more files',
          unstage: 'Unstage and Switch',
          unstageHint:
            'Moves the staged removal back into your local changes, then switches. Only the index moves, so the removal is still there on the new branch and you can stage it again.',
          unstagedSwitched: 'Switched to {{name}}, and the removal is back in your local changes',
          stashUnavailable:
            'Stash and Switch is not offered here: a removal you staged can come back without the removal, so the stash would quietly undo what you asked for.',
          stash: 'Stash and Switch',
          stashHint: 'Puts the blocking changes in a stash entry, switches, then restores them on the new branch. If they conflict there, the entry stays in the stash list.',
          stashedSwitched: 'Switched to {{name}} with your changes restored',
          // The untracked variant of 「why is there no Stash button」. The engine refuses
          // that verb as soon as one untracked row is in the plan, and the reason is
          // measured, not folkloric (`.tmp/checkoutprobe-1213/matrix32.log` FF1/FF2 and
          // `matrix33.log` II2 for the staged arm, quoted in `session.rs`
          // `checkout_branch_stashing`): parking only the tracked half leaves the file in
          // the way so git refuses again, and parking it too makes libgit2 overwrite the
          // target's version with a marker-merge that the status cannot report as a
          // conflict — then the entry is dropped. A sentence that said only "not offered"
          // would read as a missing feature.
          stashUnavailableUntracked:
            'Stash and Switch is not offered here: with an untracked file still in the way the switch is refused again, and stashing it as well can blend it into the branch version and lose the entry.',

          restoredConflicts_one:
            'Switched to {{name}}, but restoring your changes left {{count}} file in conflict and kept the stash entry',
          restoredConflicts_other:
            'Switched to {{name}}, but restoring your changes left {{count}} files in conflict and kept the stash entry',
          discard: 'Discard and Switch',
          discardHint: 'Throws the blocking changes away. This cannot be undone.',
          discardConfirmTitle: 'Discard the blocking changes?',
          // Rewritten for the 「改名」 exit. The old sentence promised that 「untracked ones
          // are deleted」, which was true of the only lane this button had before; with
          // 2.10.4's non-destructive exit in place the button is not offered when the plan
          // names an untracked row (D123 forbids deleting from here), so that half of the
          // sentence described a write this confirmation can no longer authorise. What
          // remains is what `discard_blocked` (`core/src/app/session.rs`) actually does to
          // the two kinds of row it can still be shown for: restore the tracked rows from
          // HEAD, and remove a staged new file from the index *and* from disk (its
          // `delete_added: true` — leaving it would block the switch again).
          discardConfirmBody: 'The listed files go back to their committed state and anything you changed in them is thrown away; a file you staged as new is deleted from disk too. This is not recorded as an undoable operation.',
          discardOk: 'Discard and Switch',
          switched: 'Switched to {{name}}',
          stillBlocked: 'Some files still block the switch. They are listed above.',
          // 「改名」 — DESIGN.md 2.10.4's non-destructive exit for an untracked refusal
          // (D123). Mirrors the stash lane's key inventory because the two lanes refuse
          // the same collision; the sentences differ because here the rename is one step
          // *toward* a switch rather than a retry of a verb, and there is no entry whose
          // survival can be promised. One word for the button: the compound
          // 「Rename and Switch」 would describe the second press, not the first, and the
          // first press only asks for the count.
          renameAction: 'Rename',
          renamedDoneTitle: 'Switched to {{name}}',
          renamedLabel_one: '{{count}} file moved aside',
          renamedLabel_other: '{{count}} files moved aside',
          // A byte-sequence separator spelled identically in both locales (the stash
          // lane's `renamedArrow`, `commit.eolFlipCrlfToLf` before it) but still a
          // per-locale key, so the direction stays one translatable decision.
          renamedArrow: '→',
          // Says what the right-hand name is, because nothing else on screen does: a
          // `.ai-git-conflict` sibling otherwise reads as junk the app left behind
          // (RENAME_SUFFIX, core/src/domain/stash.rs). Unlike the stash lane's note,
          // this one cannot tell the user to delete it once the verb has run — the
          // switch already ran, so what is left over is a file the user has to decide
          // about in their folder, at their own time.
          renamedNote: 'Each file keeps its contents under the new name. Rename it back to take the original name, or delete it from your folder once you no longer need it.',
          // 「改名」 pressed and the engine answered "nothing is in the way". Reachable
          // because the refusal and this read probe at different instants. It promises
          // only that the rename has nothing to do — not that the switch can now
          // succeed, which the engine has not re-checked for the tracked half.
          renameTreeCleared: 'Nothing is in the way any more, so there is nothing to rename. Try switching again.',
          renameConfirmTitle: 'Move the blocking files aside?',
          renameConfirmBody: '{{path}} will be renamed so {{name}} can be checked out. Its contents are not changed.',
          renameConfirmBodyMany_one: '{{count}} file will be renamed so {{name}} can be checked out. Their contents are not changed: {{paths}}.',
          renameConfirmBodyMany_other: '{{count}} files will be renamed so {{name}} can be checked out. Their contents are not changed: {{paths}}.',
          renameConfirmMore_one: 'and {{count}} more',
          renameConfirmMore_other: 'and {{count}} more',
          // The confirmation's two caveats, both inherited from D123 ⑪: the promise the
          // button makes is the engine's movable set, not the blocker total, and a
          // caveat-free body under that number would leave files in the way that the
          // user just agreed about but never heard were excluded.
          // `…Stays` is the no-free-name set (`free_rename_slot` ran out of candidates),
          // so this click provably will not touch them. It reuses "available name" from
          // the engine's own `checkout.rename_no_room` rather than spelling out
          // `RENAME_SUFFIX` — the vocabulary a support ticket and the refusal share.
          renameConfirmStays_one: '{{count}} of them has no available name and will stay in the way: {{paths}}.',
          renameConfirmStays_other: '{{count}} of them have no available names and will stay in the way: {{paths}}.',
          // `…Beyond` is the past-the-cap set: the engine's blocker list is capped at
          // `MAX_BLOCKED_PATHS` and the name scan covers that list only, so those
          // blockers were never examined and this write does not cover them either. It
          // says what to do (press again) rather than only that the count is bigger,
          // because 「改名」 genuinely does make progress 100 files at a time.
          renameConfirmBeyond_one: 'Another {{count}} blocking file is outside this rename; run Rename again afterwards.',
          renameConfirmBeyond_other: 'Another {{count}} blocking files are outside this rename; run Rename again afterwards.',
          // 「改名」 pressed while every blocker is out of names: nothing can move, so no
          // confirmation is shown and this replaces it. The label counts the list under
          // it; the note states the one fix, which is in the user's folder rather than
          // in the app.
          renameNoRoom_one: '{{count}} file has no available name',
          renameNoRoom_other: '{{count}} files have no available names',
          renameNoRoomNote: 'Rename cannot move these: every name it would pick is already taken. Free one up in your folder, then retry.',
          // The report's only way out. 取消 is wrong here — nothing is being cancelled —
          // and context.ok would read as a form field.
          done: 'Done',
          // The manual half stays outside the app on purpose: there is no file-rename
          // lane for working-tree files (only refs are renamed), so this points at the
          // user's own file manager rather than at a context menu that does not exist.
          renameHint: 'Rename moves the listed untracked files aside for you. You can also rename or remove them yourself in your file manager, then switch again.',
        },
      };

export const checkout_zh = {
        blocked: {
          title: '切换到 {{name}}？',
          intro: '不处理本地改动就无法切换分支。目前尚未做任何更改。',
          pathsLabel_one: '{{count}} 个文件阻碍切换',
          pathsLabel_other: '{{count}} 个文件阻碍切换',
          reasonLocal: '本地修改',
          reasonUntracked: '未跟踪',
          reasonStagedRemoval: '已暂存的删除',
          morePaths_one: '另有 {{count}} 个文件',
          morePaths_other: '另有 {{count}} 个文件',
          unstage: '取消暂存并切换',
          unstageHint:
            '把已暂存的删除退回本地改动，然后切换。只动索引，删除仍保留在新分支上，你可以重新暂存。',
          unstagedSwitched: '已切换到 {{name}}，该删除已退回本地改动',
          stashUnavailable:
            '此处不提供「贮藏并切换」：你已暂存的删除恢复后可能不再包含该删除，等于悄悄撤销了你的操作。',
          stash: '贮藏并切换',
          stashHint: '将阻碍切换的改动存入贮藏记录，切换后在新分支恢复；若恢复时冲突，该记录会保留在贮藏列表中。',
          stashedSwitched: '已切换到 {{name}} 并恢复了你的改动',
          // 与英文同源：引擎在清单里出现任何未跟踪行时都拒绝这个动词，理由来自实测
          // （`.tmp/checkoutprobe-1213/matrix32.log` FF1/FF2），见 `session.rs`
          // `checkout_branch_stashing` 的注释。只说"不提供"会被读成一个缺失的功能。
          stashUnavailableUntracked:
            '此处不提供「贮藏并切换」：只把已跟踪那一半收起来时，未跟踪文件仍在原地，切换会被再次拒绝；连它一起收起来又可能被合并成分支里的版本并丢失改动。',
          restoredConflicts_one:
            '已切换到 {{name}}，但恢复改动时 {{count}} 个文件存在冲突，贮藏条目已保留',
          restoredConflicts_other:
            '已切换到 {{name}}，但恢复改动时 {{count}} 个文件存在冲突，贮藏条目已保留',
          discard: '丢弃并切换',
          discardHint: '彻底丢弃这些阻碍切换的改动，且无法撤销。',
          discardConfirmTitle: '丢弃阻碍切换的改动？',
          // 与英文同一处更正：这条确认只在清单里没有未跟踪行时才会出现（有未跟踪行时给出口的
          // 是「改名」，D123），所以旧句里"未跟踪文件将被删除"这半句描述的是一条不会发生的写入。
          // 换成引擎实际会做的两种写入：回退到已提交状态，以及把已暂存的新文件从磁盘删掉
          // （`session.rs` `discard_blocked` 的 added 桶 + `delete_added: true`）。
          discardConfirmBody: '列出的文件将回到已提交的状态，你对它们所做的改动会被丢弃；已暂存的新文件会从磁盘删除。该操作不会被记录为可撤销操作。',
          discardOk: '丢弃并切换',
          switched: '已切换到 {{name}}',
          stillBlocked: '仍有文件阻碍切换，详见上方列表。',
          // 与贮藏车道同一套键名（D123）：两条车道拒绝的是同一类碰撞，句子不同是因为这里
          // 的改名是**朝向**切换的一步，而不是重跑某个动词，也没有条目可以承诺"仍在列表里"。
          // 按钮只用一个词：「改名并切换」描述的是第二次按下，而第一次按下只是问数量。
          renameAction: '改名',
          renamedDoneTitle: '已切换到 {{name}}',
          renamedLabel_one: '{{count}} 个文件已移开',
          renamedLabel_other: '{{count}} 个文件已移开',
          renamedArrow: '→',
          // 说明右边那个名字是什么，因为屏幕上没有第二处说明它。与贮藏车道的这句不同：这里
          // 切换已经完成，剩下的文件只能由用户在自己的文件夹里自行决定，不能催他"应用完就删"。
          renamedNote: '每个文件的内容都完整保留在新名字下。把名字改回来即可恢复原名，或在确认不再需要后于你的文件夹里删除。',
          // 按下「改名」而引擎回答"已经没有阻碍的文件"。因为拒绝与这次读取发生在不同时刻，
          // 这一分支可达。它只承诺改名无事可做，不承诺切换此时一定能成功——已跟踪那一半引擎尚未复核。
          renameTreeCleared: '已经没有阻碍的文件，无需改名。请重新切换。',
          renameConfirmTitle: '移开阻碍的文件？',
          renameConfirmBody: '将重命名 {{path}}，以便切换到 {{name}}。其内容不会改变。',
          renameConfirmBodyMany_one: '将重命名 {{count}} 个文件以便切换到 {{name}}，它们的内容不会改变：{{paths}}。',
          renameConfirmBodyMany_other: '将重命名 {{count}} 个文件以便切换到 {{name}}，它们的内容不会改变：{{paths}}。',
          renameConfirmMore_one: '等 {{count}} 个',
          renameConfirmMore_other: '等 {{count}} 个',
          // 「没有可用名字」沿用引擎自己的 `checkout.rename_no_room` 用词，而不是把
          // `RENAME_SUFFIX` 拼进句子——工单与拒绝共用同一套词汇。
          renameConfirmStays_one: '其中 {{count}} 个没有可用名字，仍会阻碍操作：{{paths}}。',
          renameConfirmStays_other: '其中 {{count}} 个没有可用名字，仍会阻碍操作：{{paths}}。',
          // 超出窗口的那部分：引擎的挡路清单被 `MAX_BLOCKED_PATHS` 截断，名字扫描只覆盖该
          // 清单，那些文件从未被探测过，本次改名也不覆盖它们。给出做法而不是只报个数，因为
          // 「改名」每 100 个文件确实在前进。
          renameConfirmBeyond_one: '另有 {{count}} 个阻碍文件不在本次改名范围内，改完后请再点一次「改名」。',
          renameConfirmBeyond_other: '另有 {{count}} 个阻碍文件不在本次改名范围内，改完后请再点一次「改名」。',
          renameNoRoom_one: '{{count}} 个文件没有可用名字',
          renameNoRoom_other: '{{count}} 个文件没有可用名字',
          renameNoRoomNote: '「改名」无法移动这些文件：它们能用的名字都被占用了。请先在你的文件夹里腾出一个名字，再重试。',
          // 报告唯一的出口。此处「取消」是错的——没有在取消任何东西；context.ok 又像表单按钮。
          done: '完成',
          // 手工那一半刻意留在应用之外：本产品没有工作树文件的改名动词（只有 ref 能改名），
          // 所以指向用户自己的文件管理器，而不是指向一个不存在的右键菜单。
          renameHint: '「改名」会替你把这些未跟踪文件移开。你也可以自己在文件管理器里重命名或删除它们，然后再切换。',
        },
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const checkout_zhTW = {
  blocked: {
    title: "切換到 {{name}}？",
    intro: "不處理本地改動就無法切換分支。目前尚未做任何更改。",
    pathsLabel_other: "{{count}} 個檔案阻礙切換",
    reasonLocal: "本地修改",
    reasonUntracked: "未跟蹤",
    reasonStagedRemoval: "已暫存的刪除",
    morePaths_other: "另有 {{count}} 個檔案",
    unstage: "取消暫存並切換",
    unstageHint: "把已暫存的刪除退回本地改動，然後切換。只動索引，刪除仍保留在新分支上，你可以重新暫存。",
    unstagedSwitched: "已切換到 {{name}}，該刪除已退回本地改動",
    stashUnavailable: "此處不提供「贮藏並切換」：你已暫存的刪除恢復後可能不再包含該刪除，等於悄悄復原了你的操作。",
    stash: "贮藏並切換",
    stashHint: "將阻礙切換的改動存入贮藏記錄，切換後在新分支恢復；若恢復時衝突，該記錄會保留在贮藏列表中。",
    stashedSwitched: "已切換到 {{name}} 並恢復了你的改動",
    stashUnavailableUntracked: "此處不提供「贮藏並切換」：只把已跟蹤那一半收起來時，未跟蹤檔案仍在原地，切換會被再次拒絕；連它一起收起來又可能被合併成分支裡的版本並丟失改動。",
    restoredConflicts_other: "已切換到 {{name}}，但恢復改動時 {{count}} 個檔案存在衝突，贮藏條目已保留",
    discard: "丟棄並切換",
    discardHint: "徹底丟棄這些阻礙切換的改動，且無法復原。",
    discardConfirmTitle: "丟棄阻礙切換的改動？",
    discardConfirmBody: "列出的檔案將回到已提交的狀態，你對它們所做的改動會被丟棄；已暫存的新檔案會從磁碟刪除。該操作不會被記錄為可復原操作。",
    discardOk: "丟棄並切換",
    switched: "已切換到 {{name}}",
    stillBlocked: "仍有檔案阻礙切換，詳見上方列表。",
    renameAction: "改名",
    renamedDoneTitle: "已切換到 {{name}}",
    renamedLabel_other: "{{count}} 個檔案已移開",
    renamedArrow: "→",
    renamedNote: "每個檔案的內容都完整保留在新名字下。把名字改回來即可恢復原名，或在確認不再需要後於你的資料夾裡刪除。",
    renameTreeCleared: "已經沒有阻礙的檔案，無需改名。請重新切換。",
    renameConfirmTitle: "移開阻礙的檔案？",
    renameConfirmBody: "將重新命名 {{path}}，以便切換到 {{name}}。其內容不會改變。",
    renameConfirmBodyMany_other: "將重新命名 {{count}} 個檔案以便切換到 {{name}}，它們的內容不會改變：{{paths}}。",
    renameConfirmMore_other: "等 {{count}} 個",
    renameConfirmStays_other: "其中 {{count}} 個沒有可用名字，仍會阻礙操作：{{paths}}。",
    renameConfirmBeyond_other: "另有 {{count}} 個阻礙檔案不在本次改名範圍內，改完後請再點一次「改名」。",
    renameNoRoom_other: "{{count}} 個檔案沒有可用名字",
    renameNoRoomNote: "「改名」無法移動這些檔案：它們能用的名字都被佔用了。請先在你的資料夾裡騰出一個名字，再重試。",
    done: "完成",
    renameHint: "「改名」會替你把這些未跟蹤檔案移開。你也可以自己在檔案管理器裡重新命名或刪除它們，然後再切換。",
  },
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const checkout_jaJP = {
  blocked: {
    title: "{{name}} に切り替えますか？",
    intro: "このブランチはローカル作業に触れずにチェックアウトできません。まだ何も変更されていません。",
    pathsLabel_other: "{{count}} 個のファイルがじゃまをしています",
    reasonLocal: "ローカルの変更",
    reasonUntracked: "未追跡",
    reasonStagedRemoval: "ステージ済みの削除",
    morePaths_other: "ほか {{count}} 個のファイル",
    unstage: "アンステージして切り替え",
    unstageHint: "ステージ済みの削除をローカルの変更に戻してから切り替えます。動くのはインデックスだけなので、削除は新しいブランチにもそのまま残っており、もう一度ステージできます。",
    unstagedSwitched: "{{name}} に切り替え、削除をローカルの変更に戻しました",
    stashUnavailable: "ここには「スタッシュして切り替え」はありません: ステージ済みの削除は削除なしで戻ってくることがあるため、スタッシュは依頼内容与りを静かに打ち消してしまいます。",
    stash: "スタッシュして切り替え",
    stashHint: "じゃまをしている変更をスタッシュ エントリに入れ、切り替えてから新しいブランチで復元します。そこで競合した場合、エントリはスタッシュ一覧に残ります。",
    stashedSwitched: "変更を復元したうえで {{name}} に切り替えました",
    stashUnavailableUntracked: "ここには「スタッシュして切り替え」はありません: 未追跡ファイルがじゃまのままだと切り替えは再度拒否され、それもスタッシュするとブランチ側のバージョンと混ざってエントリを失う可能性があります。",
    restoredConflicts_other: "{{name}} に切り替えましたが、変更の復元で {{count}} 個のファイルが競合し、スタッシュ エントリは保持されました",
    discard: "破棄して切り替え",
    discardHint: "じゃまをしている変更を破棄します。これは元に戻せません。",
    discardConfirmTitle: "じゃまをしている変更を破棄しますか？",
    discardConfirmBody: "一覧のファイルはコミット済みの状態に戻り、加えた変更はすべて破棄されます。新規としてステージしたファイルはディスクからも削除されます。これは取り消し可能な操作として記録されません。",
    discardOk: "破棄して切り替え",
    switched: "{{name}} に切り替えました",
    stillBlocked: "一部のファイルがまだ切り替えをじゃましています。上に一覧表示しています。",
    renameAction: "名前変更",
    renamedDoneTitle: "{{name}} に切り替えました",
    renamedLabel_other: "{{count}} 個のファイルをどかしました",
    renamedArrow: "→",
    renamedNote: "各ファイルは新しい名前の下で内容を保ちます。元の名前を取り戻すなら名前変更を戻し、不要になったらフォルダーから削除してください。",
    renameTreeCleared: "じゃまをしているものが無くなったため、名前変更するものがありません。もう一度切り替えてください。",
    renameConfirmTitle: "じゃまのファイルをどかしますか？",
    renameConfirmBody: "{{name}} をチェックアウトできるよう {{path}} を名前変更します。内容は変更しません。",
    renameConfirmBodyMany_other: "{{name}} をチェックアウトできるよう {{count}} 個のファイルを名前変更します。内容は変更しません: {{paths}}。",
    renameConfirmMore_other: "ほか {{count}} 件",
    renameConfirmStays_other: "うち {{count}} 個は使える名前がなく、じゃまのまま残ります: {{paths}}。",
    renameConfirmBeyond_other: "他にもう {{count}} 個のじゃまファイルはこの名前変更の対象外です。この後に再度「名前変更」を実行してください。",
    renameNoRoom_other: "{{count}} 個のファイルに使える名前がありません",
    renameNoRoomNote: "これらのファイルは名前変更でどかせません: 選ぶべき名前がすべて埋まっています。フォルダーでどれか 1 つを空けてから再試行してください。",
    done: "完了",
    renameHint: "「名前変更」は一覧の未追跡ファイルを代わりにどかします。ファイル マネージャーで自分で名前変更または削除してから、再度切り替えることもできます。",
  },
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const checkout_koKR = {
  blocked: {
    title: "{{name}}(으)로 전환할까요?",
    intro: "이 브랜치는 로컬 작업을 건드리지 않고는 체크아웃할 수 없습니다. 아직 아무것도 변경되지 않았습니다.",
    pathsLabel_other: "장애가 되는 파일 {{count}}개",
    reasonLocal: "로컬 변경",
    reasonUntracked: "추적되지 않음",
    reasonStagedRemoval: "스테이징된 삭제",
    morePaths_other: "외 {{count}}개 파일",
    unstage: "스테이징 해제 후 전환",
    unstageHint: "스테이징된 삭제를 로컬 변경으로 되돌린 뒤 전환합니다. 인덱스만 움직이므로 새 브랜치에서도 삭제는 그대로 남아 다시 스테이징할 수 있습니다.",
    unstagedSwitched: "{{name}}(으)로 전환했으며, 삭제가 로컬 변경으로 되돌아갔습니다",
    stashUnavailable: "여기서는 스태시 후 전환을 제시하지 않습니다: 스테이징한 삭제가 삭제 없이 되돌아올 수 있어, 스태시가 조용히 요청을 되돌려 버립니다.",
    stash: "스태시 후 전환",
    stashHint: "장애가 되는 변경을 스태시 항목에 넣고, 전환한 뒤 새 브랜치에서 복원합니다. 거기서 충돌하면 항목은 스태시 목록에 남습니다.",
    stashedSwitched: "변경을 복원한 채로 {{name}}(으)로 전환했습니다",
    stashUnavailableUntracked: "여기서는 스태시 후 전환을 제시하지 않습니다: 추적되지 않은 파일이 여전히 장애가 되면 전환이 다시 거부되며, 그것까지 스태시하면 브랜치 버전과 섞여 항목을 잃을 수 있습니다.",
    restoredConflicts_other: "{{name}}(으)로 전환했지만 변경을 복원하는 과정에서 파일 {{count}}개가 충돌 상태로 남았고 스태시 항목은 유지되었습니다",
    discard: "버리고 전환",
    discardHint: "장애가 되는 변경을 버립니다. 되돌릴 수 없습니다.",
    discardConfirmTitle: "장애가 되는 변경을 버릴까요?",
    discardConfirmBody: "나열된 파일이 커밋된 상태로 돌아가고 그 안에서 변경한 것이 모두 버려집니다. 새 파일로 스테이징한 것은 디스크에서도 삭제됩니다. 실행 취소 가능한 작업으로 기록되지 않습니다.",
    discardOk: "버리고 전환",
    switched: "{{name}}(으)로 전환했습니다",
    stillBlocked: "아직 일부 파일이 전환을 막고 있습니다. 위에 나열되어 있습니다.",
    renameAction: "이름 바꾸기",
    renamedDoneTitle: "{{name}}(으)로 전환했습니다",
    renamedLabel_other: "파일을 {{count}}개 옆으로 치움",
    renamedArrow: "→",
    renamedNote: "각 파일은 새 이름 아래 내용을 그대로 유지합니다. 원래 이름을 받으려면 이름을 되돌리거나, 더 이상 필요하지 않으면 폴더에서 삭제하십시오.",
    renameTreeCleared: "더 이상 장애가 되는 것이 없어 이름 바꿀 것이 없습니다. 전환을 다시 시도하십시오.",
    renameConfirmTitle: "장애가 되는 파일을 옆으로 치울까요?",
    renameConfirmBody: "{{name}}을(를) 체크아웃할 수 있도록 {{path}}의 이름을 바꿉니다. 내용은 변경되지 않습니다.",
    renameConfirmBodyMany_other: "{{name}}을(를) 체크아웃할 수 있도록 파일 {{count}}개의 이름을 바꿉니다. 내용은 변경되지 않습니다: {{paths}}.",
    renameConfirmMore_other: "외 {{count}}개",
    renameConfirmStays_other: "그중 {{count}}개는 사용 가능한 이름이 없어 계속 장애가 됩니다: {{paths}}.",
    renameConfirmBeyond_other: "장애가 되는 파일 {{count}}개가 이 이름 바꾸기 밖에 있습니다. 끝난 뒤 이름 바꾸기를 다시 실행하십시오.",
    renameNoRoom_other: "파일 {{count}}개에 사용 가능한 이름이 없습니다",
    renameNoRoomNote: "이 파일들은 치울 수 없습니다: 이름 바꾸기가 고를 이름이 모두 이미 사용 중입니다. 폴더에서 하나를 비운 뒤 다시 시도하십시오.",
    done: "완료",
    renameHint: "이름 바꾸기는 나열된 추적되지 않은 파일을 대신 옆으로 치웁니다. 파일 관리자에서 직접 이름을 바꾸거나 삭제한 뒤 전환할 수도 있습니다.",
  },
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const checkout_deDE = {
  blocked: {
    title: "Zu {{name}} wechseln?",
    intro: "Dieser Branch kann nicht ausgecheckt werden, ohne lokale Arbeit anzufassen. Es wurde noch nichts geändert.",
    pathsLabel_one: "{{count}} Datei steht im Weg",
    pathsLabel_other: "{{count}} Dateien stehen im Weg",
    reasonLocal: "Lokale Änderungen",
    reasonUntracked: "Unverfolgt",
    reasonStagedRemoval: "Vorgemerkte Löschung",
    morePaths_one: "und {{count}} weitere Datei",
    morePaths_other: "und {{count}} weitere Dateien",
    unstage: "Entstagen und wechseln",
    unstageHint: "Bewegt die vorgemerkte Löschung zurück in Ihre lokalen Änderungen und wechselt dann. Nur der Index bewegt sich; die Löschung ist daher auf dem neuen Branch weiterhin da, und Sie können sie erneut stagen.",
    unstagedSwitched: "Zu {{name}} gewechselt, und die Löschung ist zurück in Ihren lokalen Änderungen",
    stashUnavailable: "„Stashen und wechseln“ wird hier nicht angeboten: Eine von Ihnen vorgemerkte Löschung könnte ohne die Löschung zurückkommen, und der Stash würde dann stillschweigend rückgängig machen, um was Sie baten.",
    stash: "Stashen und wechseln",
    stashHint: "Legt die blockierenden Änderungen in einen Stash-Eintrag, wechselt und stellt sie dann auf dem neuen Branch wieder her. Falls sie dort konfliktieren, bleibt der Eintrag in der Stash-Liste.",
    stashedSwitched: "Mit wiederhergestellten Änderungen zu {{name}} gewechselt",
    stashUnavailableUntracked: "„Stashen und wechseln“ wird hier nicht angeboten: Wenn weiterhin eine unverfolgte Datei im Weg steht, wird der Wechsel erneut verweigert, und sie zusätzlich zu stashen kann sie in die Branch-Version einblenden und den Eintrag verlieren.",
    restoredConflicts_one: "Zu {{name}} gewechselt, aber das Wiederherstellen Ihrer Änderungen ließ {{count}} Datei im Konflikt und behielt den Stash-Eintrag",
    restoredConflicts_other: "Zu {{name}} gewechselt, aber das Wiederherstellen Ihrer Änderungen ließ {{count}} Dateien im Konflikt und behielt den Stash-Eintrag",
    discard: "Verwerfen und wechseln",
    discardHint: "Wirft die blockierenden Änderungen weg. Das kann nicht rückgängig gemacht werden.",
    discardConfirmTitle: "Die blockierenden Änderungen verwerfen?",
    discardConfirmBody: "Die aufgelisteten Dateien gehen in ihren committeten Zustand zurück, und alles, was Sie in ihnen änderten, wird weggeworfen; eine als neu vorgemerkte Datei wird auch von der Platte gelöscht. Dies wird nicht als rückgängig-machbarer Vorgang aufgezeichnet.",
    discardOk: "Verwerfen und wechseln",
    switched: "Zu {{name}} gewechselt",
    stillBlocked: "Einige Dateien blockieren den Wechsel noch. Sie sind oben aufgelistet.",
    renameAction: "Umbenennen",
    renamedDoneTitle: "Zu {{name}} gewechselt",
    renamedLabel_one: "{{count}} Datei wurde beiseitegeräumt",
    renamedLabel_other: "{{count}} Dateien wurden beiseitegeräumt",
    renamedArrow: "→",
    renamedNote: "Jede Datei behält ihren Inhalt unter dem neuen Namen. Benennen Sie sie zurück, um den ursprünglichen Namen zu nehmen, oder löschen Sie sie aus Ihrem Ordner, wenn Sie sie nicht mehr brauchen.",
    renameTreeCleared: "Nichts steht mehr im Weg, daher gibt es nichts umzubenennen. Versuchen Sie erneut zu wechseln.",
    renameConfirmTitle: "Die blockierenden Dateien beiseiteräumen?",
    renameConfirmBody: "{{path}} wird umbenannt, damit {{name}} ausgecheckt werden kann. Sein Inhalt wird nicht geändert.",
    renameConfirmBodyMany_one: "{{count}} Datei wird umbenannt, damit {{name}} ausgecheckt werden kann. Ihr Inhalt wird nicht geändert: {{paths}}.",
    renameConfirmBodyMany_other: "{{count}} Dateien werden umbenannt, damit {{name}} ausgecheckt werden kann. Ihr Inhalt wird nicht geändert: {{paths}}.",
    renameConfirmMore_one: "und {{count}} weitere",
    renameConfirmMore_other: "und {{count}} weitere",
    renameConfirmStays_one: "{{count}} davon hat keinen verfügbaren Namen und wird im Weg bleiben: {{paths}}.",
    renameConfirmStays_other: "{{count}} davon haben keine verfügbaren Namen und werden im Weg bleiben: {{paths}}.",
    renameConfirmBeyond_one: "Weitere {{count}} blockierende Datei liegt außerhalb dieser Umbenennung; führen Sie „Umbenennen“ danach erneut aus.",
    renameConfirmBeyond_other: "Weitere {{count}} blockierende Dateien liegen außerhalb dieser Umbenennung; führen Sie „Umbenennen“ danach erneut aus.",
    renameNoRoom_one: "{{count}} Datei hat keinen verfügbaren Namen",
    renameNoRoom_other: "{{count}} Dateien haben keine verfügbaren Namen",
    renameNoRoomNote: "Umbenennen kann diese nicht bewegen: Jeder Name, den es wählen würde, ist bereits vergeben. Machen Sie in Ihrem Ordner einen frei und versuchen Sie es erneut.",
    done: "Fertig",
    renameHint: "„Umbenennen“ räumt die aufgelisteten unverfolgten Dateien für Sie beiseite. Sie können sie auch selbst im Datei-Manager umbenennen oder entfernen und dann erneut wechseln.",
  },
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const checkout_frFR = {
  blocked: {
    title: "Basculer sur {{name}} ?",
    intro: "Cette branche ne peut pas être checkoutée sans toucher le travail local. Rien n'a encore été changé.",
    pathsLabel_one: "{{count}} fichier est en travers",
    pathsLabel_other: "{{count}} fichiers sont en travers",
    reasonLocal: "Modifications locales",
    reasonUntracked: "Non suivi",
    reasonStagedRemoval: "Suppression préparée",
    morePaths_one: "et {{count}} fichier de plus",
    morePaths_other: "et {{count}} fichiers de plus",
    unstage: "Dépréparer et basculer",
    unstageHint: "Replace la suppression préparée dans vos modifications locales, puis bascule. Seul l'index bouge ; la suppression est donc toujours là sur la nouvelle branche et vous pouvez la préparer de nouveau.",
    unstagedSwitched: "Bascule sur {{name}} effectuée, et la suppression est revenue dans vos modifications locales",
    stashUnavailable: "« Mettre en stash et basculer » n'est pas proposé ici : une suppression que vous avez préparée peut revenir sans la suppression ; le stash déferait donc silencieusement ce que vous avez demandé.",
    stash: "Mettre en stash et basculer",
    stashHint: "Met les modifications bloquantes dans une entrée de stash, bascule, puis les restaure sur la nouvelle branche. Si elles entrent en conflit là-bas, l'entrée reste dans la liste des stash.",
    stashedSwitched: "Bascule sur {{name}} effectuée avec vos modifications restaurées",
    stashUnavailableUntracked: "« Mettre en stash et basculer » n'est pas proposé ici : avec un fichier non suivi toujours en travers, la bascule est de nouveau refusée, et le mettre en stash aussi peut le fondre dans la version de la branche et perdre l'entrée.",
    restoredConflicts_one: "Bascule sur {{name}} effectuée, mais la restauration de vos modifications a laissé {{count}} fichier en conflit et a gardé l'entrée de stash",
    restoredConflicts_other: "Bascule sur {{name}} effectuée, mais la restauration de vos modifications a laissé {{count}} fichiers en conflit et a gardé l'entrée de stash",
    discard: "Écarter et basculer",
    discardHint: "Jette les modifications bloquantes. Cela ne peut pas être annulé.",
    discardConfirmTitle: "Écarter les modifications bloquantes ?",
    discardConfirmBody: "Les fichiers listés reviennent à leur état validé et tout ce que vous y avez changé est jeté ; un fichier que vous avez préparé comme nouveau est aussi supprimé du disque. Ceci n'est pas enregistré comme opération annulable.",
    discardOk: "Écarter et basculer",
    switched: "Bascule sur {{name}} effectuée",
    stillBlocked: "Certains fichiers bloquent encore la bascule. Ils sont listés ci-dessus.",
    renameAction: "Renommer",
    renamedDoneTitle: "Bascule sur {{name}} effectuée",
    renamedLabel_one: "{{count}} fichier écarté",
    renamedLabel_other: "{{count}} fichiers écartés",
    renamedArrow: "→",
    renamedNote: "Chaque fichier garde son contenu sous le nouveau nom. Renommez-le en arrière pour reprendre le nom d'origine, ou supprimez-le de votre dossier quand vous n'en avez plus besoin.",
    renameTreeCleared: "Plus rien n'est en travers ; il n'y a donc rien à renommer. Essayez de basculer de nouveau.",
    renameConfirmTitle: "Écarter les fichiers bloquants ?",
    renameConfirmBody: "{{path}} sera renommé pour que {{name}} puisse être checkouté. Son contenu n'est pas changé.",
    renameConfirmBodyMany_one: "{{count}} fichier sera renommé pour que {{name}} puisse être checkouté. Leurs contenus ne sont pas changés : {{paths}}.",
    renameConfirmBodyMany_other: "{{count}} fichiers seront renommés pour que {{name}} puisse être checkouté. Leurs contenus ne sont pas changés : {{paths}}.",
    renameConfirmMore_one: "et {{count}} de plus",
    renameConfirmMore_other: "et {{count}} de plus",
    renameConfirmStays_one: "{{count}} d'entre eux n'a pas de nom disponible et restera en travers : {{paths}}.",
    renameConfirmStays_other: "{{count}} d'entre eux n'ont pas de noms disponibles et resteront en travers : {{paths}}.",
    renameConfirmBeyond_one: "Encore {{count}} fichier bloquant est hors de ce renommage ; exécutez Renommer de nouveau ensuite.",
    renameConfirmBeyond_other: "Encore {{count}} fichiers bloquants sont hors de ce renommage ; exécutez Renommer de nouveau ensuite.",
    renameNoRoom_one: "{{count}} fichier n'a pas de nom disponible",
    renameNoRoom_other: "{{count}} fichiers n'ont pas de noms disponibles",
    renameNoRoomNote: "Renommer ne peut pas déplacer ceux-ci : chaque nom qu'il choisirait est déjà pris. Libérez-en un dans votre dossier, puis réessayez.",
    done: "Terminé",
    renameHint: "Renommer écarte pour vous les fichiers non suivis listés. Vous pouvez aussi les renommer ou les retirer vous-même dans votre gestionnaire de fichiers, puis basculer de nouveau.",
  },
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const checkout_esES = {
  blocked: {
    title: "¿Cambiar a {{name}}?",
    intro: "Esta rama no puede activarse sin tocar el trabajo local. Todavía no ha cambiado nada.",
    pathsLabel_one: "{{count}} archivo estorba el paso",
    pathsLabel_other: "{{count}} archivos estorban el paso",
    reasonLocal: "Cambios locales",
    reasonUntracked: "Sin seguimiento",
    reasonStagedRemoval: "Eliminación preparada",
    morePaths_one: "y {{count}} archivo más",
    morePaths_other: "y {{count}} archivos más",
    unstage: "Quitar de preparados y cambiar",
    unstageHint: "Devuelve la eliminación preparada a sus cambios locales y luego cambia. Solo se mueve el índice, por lo que la eliminación sigue estando en la rama nueva y puede volver a prepararla.",
    unstagedSwitched: "Se cambió a {{name}}, y la eliminación ha vuelto a sus cambios locales",
    stashUnavailable: "Aquí no se ofrece «Guardar en el stash y cambiar»: una eliminación que preparó puede volver sin la eliminación, por lo que el stash desharía en silencio lo que usted pidió.",
    stash: "Guardar en el stash y cambiar",
    stashHint: "Pone los cambios que bloquean en una entrada de stash, cambia y luego los restaura en la rama nueva. Si entran en conflicto allí, la entrada queda en la lista de stash.",
    stashedSwitched: "Se cambió a {{name}} con sus cambios restaurados",
    stashUnavailableUntracked: "Aquí no se ofrece «Guardar en el stash y cambiar»: con un archivo sin seguimiento aún estorbando, el cambio se vuelve a rechazar, y guardarlo también en el stash puede mezclarlo con la versión de la rama y perder la entrada.",
    restoredConflicts_one: "Se cambió a {{name}}, pero restaurar sus cambios dejó {{count}} archivo en conflicto y conservó la entrada de stash",
    restoredConflicts_other: "Se cambió a {{name}}, pero restaurar sus cambios dejó {{count}} archivos en conflicto y conservó la entrada de stash",
    discard: "Descartar y cambiar",
    discardHint: "Tira los cambios que bloquean. Esto no puede deshacerse.",
    discardConfirmTitle: "¿Descartar los cambios que bloquean?",
    discardConfirmBody: "Los archivos listados vuelven a su estado confirmado y todo lo que cambió en ellos se descarta; un archivo que preparó como nuevo se elimina también del disco. Esto no se registra como una operación deshacible.",
    discardOk: "Descartar y cambiar",
    switched: "Se cambió a {{name}}",
    stillBlocked: "Algunos archivos todavía bloquean el cambio. Están listados arriba.",
    renameAction: "Renombrar",
    renamedDoneTitle: "Se cambió a {{name}}",
    renamedLabel_one: "{{count}} archivo apartado",
    renamedLabel_other: "{{count}} archivos apartados",
    renamedArrow: "→",
    renamedNote: "Cada archivo conserva su contenido con el nombre nuevo. Renómbrelo de vuelta para recuperar el nombre original, o elimínelo de su carpeta cuando ya no lo necesite.",
    renameTreeCleared: "Ya no hay nada estorbando el paso, por lo que no hay nada que renombrar. Vuelva a intentar el cambio.",
    renameConfirmTitle: "¿Apartar los archivos que bloquean?",
    renameConfirmBody: "{{path}} se renombrará para poder activar {{name}}. Su contenido no se modifica.",
    renameConfirmBodyMany_one: "{{count}} archivo se renombrará para poder activar {{name}}. Su contenido no se modifica: {{paths}}.",
    renameConfirmBodyMany_other: "{{count}} archivos se renombrarán para poder activar {{name}}. Su contenido no se modifica: {{paths}}.",
    renameConfirmMore_one: "y {{count}} más",
    renameConfirmMore_other: "y {{count}} más",
    renameConfirmStays_one: "{{count}} de ellos no tiene un nombre disponible y seguirá estorbando: {{paths}}.",
    renameConfirmStays_other: "{{count}} de ellos no tienen nombres disponibles y seguirán estorbando: {{paths}}.",
    renameConfirmBeyond_one: "Otro {{count}} archivo que bloquea queda fuera de este renombrado; ejecute Renombrar de nuevo después.",
    renameConfirmBeyond_other: "Otros {{count}} archivos que bloquean quedan fuera de este renombrado; ejecute Renombrar de nuevo después.",
    renameNoRoom_one: "{{count}} archivo no tiene un nombre disponible",
    renameNoRoom_other: "{{count}} archivos no tienen nombres disponibles",
    renameNoRoomNote: "Renombrar no puede mover estos: todos los nombres que elegiría ya están en uso. Libere uno en su carpeta y vuelva a intentarlo.",
    done: "Hecho",
    renameHint: "Renombrar aparta por usted los archivos sin seguimiento listados. También puede renombrarlos o quitarlos usted mismo en su explorador de archivos y cambiar después.",
  },
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const checkout_ruRU = {
  blocked: {
    title: "Переключиться на {{name}}?",
    intro: "Эту ветку нельзя извлечь, не затронув локальную работу. Пока ничего не изменено.",
    pathsLabel_one: "На пути стоит {{count}} файл",
    pathsLabel_few: "На пути стоят {{count}} файла",
    pathsLabel_many: "На пути стоят {{count}} файлов",
    pathsLabel_other: "На пути стоят {{count}} файлов",
    reasonLocal: "Локальные изменения",
    reasonUntracked: "Неотслеживаемый",
    reasonStagedRemoval: "Удаление в индексе",
    morePaths_one: "и ещё {{count}} файл",
    morePaths_few: "и ещё {{count}} файла",
    morePaths_many: "и ещё {{count}} файлов",
    morePaths_other: "и ещё {{count}} файлов",
    unstage: "Убрать из индекса и переключить",
    unstageHint: "Возвращает удаление из индекса в ваши локальные изменения, затем переключает. Меняется только индекс, поэтому удаление останется и на новой ветке, и его можно снова добавить в индекс.",
    unstagedSwitched: "Переключено на {{name}}, удаление вернулось в ваши локальные изменения",
    stashUnavailable: "«Stash и переключить» здесь не предлагается: удаление из индекса может вернуться без самого удаления, и тогда stash молча отменит то, о чём вы просили.",
    stash: "Stash и переключить",
    stashHint: "Помещает мешающие изменения в запись stash, переключает, затем восстанавливает их на новой ветке. Если там будет конфликт, запись останется в списке stash.",
    stashedSwitched: "Переключено на {{name}} с восстановлением ваших изменений",
    stashUnavailableUntracked: "«Stash и переключить» здесь не предлагается: с неотслеживаемым файлом, всё ещё стоящим на пути, переключение снова будет отклонено, а помещение его в stash тоже может слить его с версией ветки и потерять запись.",
    restoredConflicts_one: "Переключено на {{name}}, но восстановление изменений оставило {{count}} файл в конфликте, и запись stash сохранена",
    restoredConflicts_few: "Переключено на {{name}}, но восстановление изменений оставило {{count}} файла в конфликте, и запись stash сохранена",
    restoredConflicts_many: "Переключено на {{name}}, но восстановление изменений оставило {{count}} файлов в конфликте, и запись stash сохранена",
    restoredConflicts_other: "Переключено на {{name}}, но восстановление изменений оставило {{count}} файлов в конфликте, и запись stash сохранена",
    discard: "Отменить изменения и переключить",
    discardHint: "Выбрасывает мешающие изменения. Это нельзя отменить.",
    discardConfirmTitle: "Отменить мешающие изменения?",
    discardConfirmBody: "Перечисленные файлы вернутся в закоммиченное состояние, и всё, что вы в них меняли, будет выброшено; файл, добавленный вами в индекс как новый, также будет удалён с диска. Это не записывается как отменяемая операция.",
    discardOk: "Отменить изменения и переключить",
    switched: "Переключено на {{name}}",
    stillBlocked: "Некоторые файлы всё ещё мешают переключению. Они перечислены выше.",
    renameAction: "Переименовать",
    renamedDoneTitle: "Переключено на {{name}}",
    renamedLabel_one: "{{count}} файл убран с дороги",
    renamedLabel_few: "{{count}} файла убраны с дороги",
    renamedLabel_many: "{{count}} файлов убраны с дороги",
    renamedLabel_other: "{{count}} файлов убраны с дороги",
    renamedArrow: "→",
    renamedNote: "Каждый файл сохраняет содержимое под новым именем. Переименуйте его обратно, чтобы вернуть исходное имя, или удалите из своей папки, когда он больше не нужен.",
    renameTreeCleared: "На дороге больше ничего нет, поэтому переименовывать нечего. Попробуйте переключиться снова.",
    renameConfirmTitle: "Убрать мешающие файлы с дороги?",
    renameConfirmBody: "{{path}} будет переименован, чтобы стало возможным извлечение {{name}}. Его содержимое не меняется.",
    renameConfirmBodyMany_one: "{{count}} файл будет переименован, чтобы стало возможным извлечение {{name}}. Его содержимое не меняется: {{paths}}.",
    renameConfirmBodyMany_few: "{{count}} файла будут переименованы, чтобы стало возможным извлечение {{name}}. Их содержимое не меняется: {{paths}}.",
    renameConfirmBodyMany_many: "{{count}} файлов будут переименованы, чтобы стало возможным извлечение {{name}}. Их содержимое не меняется: {{paths}}.",
    renameConfirmBodyMany_other: "{{count}} файлов будут переименованы, чтобы стало возможным извлечение {{name}}. Их содержимое не меняется: {{paths}}.",
    renameConfirmMore_one: "и ещё {{count}}",
    renameConfirmMore_few: "и ещё {{count}}",
    renameConfirmMore_many: "и ещё {{count}}",
    renameConfirmMore_other: "и ещё {{count}}",
    renameConfirmStays_one: "Для {{count}} из них нет доступного имени, и он останется на дороге: {{paths}}.",
    renameConfirmStays_few: "Для {{count}} из них нет доступных имён, и они останутся на дороге: {{paths}}.",
    renameConfirmStays_many: "Для {{count}} из них нет доступных имён, и они останутся на дороге: {{paths}}.",
    renameConfirmStays_other: "Для {{count}} из них нет доступных имён, и они останутся на дороге: {{paths}}.",
    renameConfirmBeyond_one: "Ещё {{count}} мешающий файл вне этого переименования; выполните «Переименовать» снова после него.",
    renameConfirmBeyond_few: "Ещё {{count}} мешающих файла вне этого переименования; выполните «Переименовать» снова после него.",
    renameConfirmBeyond_many: "Ещё {{count}} мешающих файлов вне этого переименования; выполните «Переименовать» снова после него.",
    renameConfirmBeyond_other: "Ещё {{count}} мешающих файлов вне этого переименования; выполните «Переименовать» снова после него.",
    renameNoRoom_one: "У {{count}} файла нет доступного имени",
    renameNoRoom_few: "У {{count}} файла нет доступных имён",
    renameNoRoom_many: "У {{count}} файлов нет доступных имён",
    renameNoRoom_other: "У {{count}} файлов нет доступных имён",
    renameNoRoomNote: "Переименование не может сдвинуть эти файлы: все имена, которые оно бы выбрало, уже заняты. Освободите одно в своей папке, затем повторите попытку.",
    done: "Готово",
    renameHint: "«Переименовать» уберёт перечисленные неотслеживаемые файлы за вас. Вы также можете переименовать или удалить их сами в файловом менеджере, затем переключиться снова.",
  },
};
