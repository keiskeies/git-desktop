/**
 * Copy for the `inlineEdit` namespace (DESIGN.md 2.3 row ⑨ 「✎ 编辑 | 在 diff 中
 * 内联编辑（不支持则回退外部编辑器）」), en-US then zh-CN.
 *
 * The namespace is `inlineEdit`, not `edit`, twice over for the same reason
 * `ignoreFile` spells its name out: the engine already owns `edit.*`
 * (`edit.refuse.*`, `edit.save.*`) for the read/write lane's refusal sentences,
 * and the screen catalogue wins per leaf when the two are deep-merged — a screen
 * leaf named `refuse` or `save` would sit exactly where the engine nests
 * `refuse.stale`, and the engine sentence would stop resolving with no gate able
 * to see it. The app's own `edit` namespace is a third thing (the text
 * undo/redo/cut/copy menu), so reusing that name would put three meanings on one
 * prefix. Disjoint namespaces make the collision unrepresentable.
 *
 * No size, budget or line-count value appears here. The inline budget and the
 * caps that make a file unreadable are Rust constants and reach this copy as
 * `{{bytes}}` / `{{maxBytes}}` from the engine's own `too_large` answer, so the
 * sentence cannot quote a number the engine has since changed.
 */

export const inlineEdit_en = {
        // One row in the diff toolbar and one item in the file menus: the same
        // words, because it is the same command seen from two places. Named for
        // the object rather than the mode — 「Inline Edit」 describes the panel,
        // and a user choosing a menu item is thinking about the file.
        title: 'Edit file',
        // What the surface is: the file itself, not the diff. The diff stays one
        // keystroke away (the tab is still there), so the sentence's job is to say
        // what saving here does — write this file — rather than to sell a feature.
        hint: 'Saves to this file in the working tree. Line endings and the trailing line break are kept as the file has them unless you change them below.',
        save: 'Save file',
        // The size is the engine's `writtenBytes` — the bytes on disk after the BOM
        // and the terminator policy were applied — because that difference is the
        // whole reason the answer carries a size.
        saved: 'File written ({{size}})',
        dirty: 'Unsaved changes',
        // The create-on-save case, said before the first keystroke rather than in a
        // confirmation after it: 「this file is not there yet」 is the fact that makes
        // an empty body normal.
        createHint: 'This file does not exist yet. Saving creates it.',
        // The trailing-break state, using git's own words for it. Diff readers
        // already meet 「\ No newline at end of file」 in the diff itself, so the
        // phrase is recognition rather than jargon here.
        factEndings: 'Line endings',
        factLines: 'Lines',
        // The count is the engine's fact about the file, never about the textarea
        // (lib/inlineEdit.factChips), so while the text is edited the label says
        // which of the two it describes.
        factLinesSaved: 'Lines as saved',
        factBom: 'Byte-order mark',
        factBomYes: 'Present',
        factSize: 'Size',
        // Same honesty rule as 「Lines as saved」: the size is the file's, not the
        // pending write's, so while the text is dirty the label says which of the two
        // it describes.
        factSizeSaved: 'Size as saved',
        factState: 'State',
        factMissing: 'Not created yet',
        // The two facts a textarea structurally cannot carry, each with the reason
        // it is a control instead of an invisible default. 「Keep」 is used rather
        // than 「preserve」 because the value is what the panel will do, and a plain
        // verb reads as a promise about the next save.
        terminatorLabel: 'Line endings to save',
        terminatorKeep: 'Keep the file’s own',
        terminatorLf: 'LF (Unix)',
        terminatorCrlf: 'CRLF (Windows)',
        finalNewlineLabel: 'Last line',
        finalNewlineKeep: 'Keep as typed',
        finalNewlineAdd: 'End with a line break',
        finalNewlineRemove: 'Remove the line break',
        // A deliberate change of convention rewrites every line of the file, which
        // is worth one sentence before the save rather than a surprise in the diff
        // afterwards. Only shown when the choice differs from what the file has.
        terminatorRewrites: 'This rewrites the line endings of every line in the file.',
        // The two one-byte consequences of the 「Last line」 control, each naming the
        // state the file is in *and* what the save does to it. Spelled as two
        // sentences rather than one 「this changes how the file ends」 because a
        // one-byte change is invisible in the diff text: the only way the save stays
        // unsurprising is for the panel to say which way it goes (lib/inlineEdit
        // .trailingBreakNotice).
        finalNewlineNoticeAdd: 'The file ends without a line break; saving adds one.',
        finalNewlineNoticeRemove: 'The file ends with a line break; saving removes it.',
        // BOM is not a control: adding one to a file that never had one changes the
        // file's identity rather than its content, so the panel reports it and keeps
        // it out of reach (lib/inlineEdit.EditFacts.bom).
        bomHint: 'The byte-order mark is written back exactly as the file has it.',
        // A file whose lines do not agree on one ending cannot round-trip through a
        // text widget: the widget holds only one kind of break, so no policy this
        // panel offers writes those bytes back. Said once at the top of the panel
        // because it is a property of the file, not of a choice the user makes — the
        // per-control sentences below would each be true but none of them would say
        // "this file is the unusual one" (lib/inlineEdit.panelNotices).
        noticeMixed: 'This file uses more than one kind of line ending, which a text editor cannot hold. Any save rewrites every line ending in it.',
        externalHint: 'For files the inline editor will not open, or for editing outside this app.',
        // The read lane's own spinner sentence. `common.loading` says only
        // 「Loading…」, which in this panel is ambiguous in the one place it matters:
        // the user needs to know the *file* is being read, because the alternative is
        // a refusal notice rather than a longer wait.
        loading: 'Reading the file…',
        // The read fault's only honest action. Distinct from `inlineEdit.reload`
        // because the situations differ: a fault never produced a document, so nothing
        // is being re-loaded — the read is simply attempted again.
        retry: 'Try again',
        // The panel's own dismiss button. Named for where it goes rather than for the
        // glyph, because the tab stays open and the diff comes back: 「Close」 in this
        // app means destroying a tab, and this button must not read as that.
        hide: 'Back to the diff',
        // The live size of the text that would be written, beside the file's own size
        // from the facts row. Named for what it is rather than "new size", because the
        // row above already uses 「Size as saved」 and the pair is the point: the two
        // numbers are what make an oversized paste legible before the engine refuses
        // the save (`lib/inlineEdit.utf8Length` is an estimate and never a gate).
        pendingSize: 'Text to save: {{size}}',
        refuseNotText: 'This file is not text, so the editor cannot open it.',
        refuseNotUtf8: 'This file is not UTF-8, so the editor cannot open it.',
        // Both numbers, from the engine's answer: the honest sentence names the size
        // it found and the budget it checked.
        refuseTooLarge: 'This file is {{bytes}} and the inline editor opens up to {{maxBytes}}.',
        refuseLoneCr: 'This file ends its lines with a single carriage return, which the editor cannot open.',
        refuseNotFile: 'This path is not a file, so there is nothing here to edit.',
        // Staleness is the refusal with a next step that costs something: the editor
        // may hold the better version, so the reload asks first (see reloadTitle).
        refuseStale: 'This file changed on disk after it was opened, so nothing was overwritten.',
        refuseLoneBreak: 'The text contains a line break made of a single carriage return, which git does not count as a line.',
        refuseNothingToWrite: 'There is nothing to write: an empty file cannot also end with a line break.',
        stepExternal: 'Open it in the external editor instead.',
        stepReload: 'Reload the file to keep editing the newer content.',
        stepTerminator: 'Choose a line-ending style above to save.',
        reload: 'Reload from disk',
        reloadTitle: 'Reload this file?',
        // The loss is named because it is real: the editor may hold work the disk
        // does not have, which is exactly why a staleness refusal did not overwrite.
        reloadBody: 'Reloading shows what is on disk now and replaces the text in the editor.',
        reloadOk: 'Reload',
        discardTitle: 'Discard changes?',
        discardBody: 'The text in the editor has not been saved to the file.',
        discardOk: 'Discard',
        // The same decision asked from outside the panel, where the reader needs to
        // know *which* file is at stake: the panel shows its own path, a tab strip
        // does not (lib/editGuard). One group for the single case, one for the bulk
        // case, because 「Discard changes in src/app.ts?」 and 「Discard 4 unsaved
        // files?」 are different questions and one template would have to be vague
        // about both. Cancel is the engine's `context.cancel`, not a new leaf — the
        // safe answer is always spelled the same way in this app.
        discardOneTitle: 'Discard changes in {{path}}?',
        discardOneBody: 'Closing this tab throws away text that has not been written to the file.',
        discardManyTitle_one: 'Discard {{count}} unsaved file?',
        discardManyTitle_other: 'Discard {{count}} unsaved files?',
        discardManyBody: 'Closing these tabs throws away text that has not been written: {{paths}}.',
        // The tail of a named list that had to stop. The named part is joined with
        // `Intl.ListFormat` (lib/editGuard), so this only has to say that names are
        // missing and how many.
        discardMore_one: 'and {{count}} more',
        discardMore_other: 'and {{count}} more',
        // Why a repository-level close does not ask "discard?" and instead refuses.
        // Closing a repository destroys the engine session, so a single yes/no over
        // several files would both lose work and make it unrecoverable; the honest
        // answer points at the per-tab decisions instead (lib/editGuard).
        blockRepoDirty: 'Close the tabs with unsaved files first, one at a time.',
        // Why a disabled Save is disabled. A control whose state is unexplained
        // reads as broken (DESIGN.md 4.10 honesty rules), and the same reason serves
        // the toolbar button, the Save button and the Ctrl+S row.
        blockUnavailable: 'This file is not open for editing.',
        blockNotLoaded: 'The file could not be read, so there is nothing to save.',
        blockNothingChanged: 'Nothing has changed since the file was read.',
        blockBusy: 'A read or a save is already running.',
        // Why the ✎ itself is grey on a `staged`/`commit`/`stash` tab — the one block
        // sentence that is about the *entry point* rather than the open panel. It states
        // the fact (`StageScope.editable`, lib/stageScope.ts:74-86: those tabs show index
        // or historical bytes, so an in-place write would contradict the diff on screen)
        // and stops there; pointing the user at 「a working-tree diff」 would be a second
        // claim, because a worktree tab for that path may not be open at all. Greyed with
        // a reason rather than hidden (D52③), same posture as the blame toggle.
        blockNotWorktree: 'This diff shows committed or staged content, not the working-tree file.',
        // Staging reads the file as it is on disk, so a dirty buffer would have the index
        // record bytes the user can no longer see on screen. The panel cannot write the
        // buffer as part of a stage, so the honest answer is to say which action unblocks
        // the button rather than to let the stage quietly disagree with the editor.
        blockStageWhileDirty: 'This file has unsaved changes in the editor. Save them before staging.',
        // The revert row's own refusal, not a reuse of `blockStageWhileDirty`. Staging reads
        // the disk and would record bytes the user cannot see; a revert WRITES the disk, so
        // the loss runs the other way — the file on disk stops matching what the buffer was
        // edited against, and saving afterwards silently undoes the revert. The sentence
        // therefore names the overwrite and offers both exits (save or close the editor),
        // which the stage sentence has no reason to do. Same gate as the toolbar ✎ and the
        // menu row (`DiffArea`'s `revertBlockedReason`), one key for both surfaces.
        blockRevertWhileDirty:
          'This file has unsaved changes in the editor. A revert rewrites the file on disk, so save or discard them first.',
      };

export const inlineEdit_zh = {
        title: '编辑文件',
        hint: '保存到工作区中的这个文件。行尾与末尾换行默认保持文件原有样子，除非你在下方更改。',
        save: '保存文件',
        saved: '已写入文件（{{size}}）',
        dirty: '有未保存的更改',
        createHint: '该文件尚不存在，保存后将创建。',
        factEndings: '行尾',
        factLines: '行数',
        factLinesSaved: '已保存时的行数',
        factBom: '字节顺序标记',
        factBomYes: '存在',
        factSize: '大小',
        factSizeSaved: '已保存时的大小',
        factState: '状态',
        factMissing: '尚未创建',
        terminatorLabel: '保存使用的行尾',
        terminatorKeep: '保持文件原有行尾',
        terminatorLf: 'LF（Unix）',
        terminatorCrlf: 'CRLF（Windows）',
        finalNewlineLabel: '最后一行',
        finalNewlineKeep: '按输入保留',
        finalNewlineAdd: '以换行结尾',
        finalNewlineRemove: '去掉末尾换行',
        terminatorRewrites: '这会重写该文件每一行的行尾。',
        // The two directions of the 「最后一行」 control, each naming the state the file
        // is in and what the save does — a one-byte change is invisible in the diff text,
        // so the sentence is the only place the user can check it. Mirrors the en pair.
        finalNewlineNoticeAdd: '该文件末尾没有换行，保存会补上一个。',
        finalNewlineNoticeRemove: '该文件末尾有换行，保存会去掉它。',
        bomHint: '字节顺序标记将按文件原有状态原样写回。',
        noticeMixed: '该文件同时使用多种行尾，文本编辑器无法保留这种混用。任何保存都会重写该文件的每一行行尾。',
        externalHint: '用于内联编辑器无法打开的文件，或需要在应用外编辑时。',
        // 同 en-US：这里的加载必须说是「读文件」，因为另一种可能是拒绝提示而不是多等一会儿。
        loading: '正在读取文件…',
        // 与 reload 不同：读取失败时从来没有产生过文档，因此不是重新加载，只是再试一次。
        retry: '重试',
        // 命名回到哪里，而不是描述图标：标签仍在，返回的是 diff。本应用里「关闭」意味着销毁标签。
        hide: '返回 Diff',
        // 与上方「已保存时的大小」成对，这正是重点：两个数字共同说明待保存文本有多长。
        pendingSize: '待保存文本：{{size}}',
        refuseNotText: '该文件不是文本，编辑器无法打开。',
        refuseNotUtf8: '该文件不是 UTF-8，编辑器无法打开。',
        refuseTooLarge: '该文件为 {{bytes}}，内联编辑器最多打开 {{maxBytes}}。',
        refuseLoneCr: '该文件的行尾是单个回车，编辑器无法打开。',
        refuseNotFile: '该路径不是文件，没有可编辑的内容。',
        refuseStale: '该文件在打开后被磁盘上的改动更新，因此未覆盖任何内容。',
        refuseLoneBreak: '文本中存在仅由一个回车构成的换行，git 不把它算作换行。',
        refuseNothingToWrite: '没有可写入的内容：空文件不可能同时以换行结尾。',
        stepExternal: '改为在外部编辑器中打开。',
        stepReload: '重新加载该文件以继续编辑较新的内容。',
        stepTerminator: '请在上方选择一种行尾风格后再保存。',
        reload: '从磁盘重新加载',
        reloadTitle: '重新加载此文件？',
        reloadBody: '重新加载会显示磁盘上的当前内容，并替换编辑器中的文本。',
        reloadOk: '重新加载',
        discardTitle: '放弃更改？',
        discardBody: '编辑器中的文本尚未写入文件。',
        discardOk: '放弃',
        discardOneTitle: '放弃 {{path}} 中的更改？',
        discardOneBody: '关闭该标签会丢弃尚未写入文件的文本。',
        discardManyTitle_one: '放弃 {{count}} 个未保存的文件？',
        discardManyTitle_other: '放弃 {{count}} 个未保存的文件？',
        discardManyBody: '关闭这些标签会丢弃尚未写入的文本：{{paths}}。',
        discardMore_one: '以及另外 {{count}} 个',
        discardMore_other: '以及另外 {{count}} 个',
        blockRepoDirty: '请先逐个关闭含有未保存文件的标签。',
        blockUnavailable: '该文件当前未打开编辑。',
        blockNotLoaded: '该文件未能读取，因此没有可保存的内容。',
        blockNothingChanged: '自读取该文件后没有任何改动。',
        blockBusy: '已有读取或保存正在进行。',
        // 同 en-US：这句说的是入口本身，而不是已打开的面板；只陈述事实（该 diff 的不是工作区字节），
        // 不指路「去看工作区 diff」，因为该路径的工作区标签未必存在。置灰并给理由而非隐藏（D52③）。
        blockNotWorktree: '该 Diff 显示的是已提交或已暂存内容，不是工作区文件。',
        // 同 en-US：暂存读的是磁盘内容，缓冲区未保存时索引记录的不是屏幕上的字节，
        // 因此说明哪个操作能解锁，而不是让暂存与编辑器悄悄不一致。
        blockStageWhileDirty: '该文件在编辑器中有未保存的更改，请先保存再暂存。',
        // 还原行自己的拒绝语，不复用 blockStageWhileDirty。暂存读的是磁盘，只会让索引记下用户
        // 看不到的字节；还原是直接写磁盘，方向相反——磁盘上的文件不再与缓冲区编辑时的内容一致，
        // 之后再保存就会把刚才的还原悄悄抵消。因此这句话说明的是覆盖，并给出两条出路（保存或丢弃），
        // 这是暂存那句没有理由承担的信息。与工具栏 ✎、右键菜单行共用同一判定与同一个 key。
        blockRevertWhileDirty: '该文件在编辑器中有未保存的更改。还原会重写磁盘上的文件，请先保存或丢弃这些更改。',
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const inlineEdit_zhTW = {
  title: "編輯檔案",
  hint: "儲存到工作區中的這個檔案。行尾與末尾換行預設保持檔案原有樣子，除非你在下方更改。",
  save: "儲存檔案",
  saved: "已寫入檔案（{{size}}）",
  dirty: "有未儲存的更改",
  createHint: "該檔案尚不存在，儲存後將建立。",
  factEndings: "行尾",
  factLines: "行數",
  factLinesSaved: "已儲存時的行數",
  factBom: "位元組順序標記",
  factBomYes: "存在",
  factSize: "大小",
  factSizeSaved: "已儲存時的大小",
  factState: "狀態",
  factMissing: "尚未建立",
  terminatorLabel: "儲存使用的行尾",
  terminatorKeep: "保持檔案原有行尾",
  terminatorLf: "LF（Unix）",
  terminatorCrlf: "CRLF（Windows）",
  finalNewlineLabel: "最後一行",
  finalNewlineKeep: "按輸入保留",
  finalNewlineAdd: "以換行結尾",
  finalNewlineRemove: "去掉末尾換行",
  terminatorRewrites: "這會重寫該檔案每一行的行尾。",
  finalNewlineNoticeAdd: "該檔案末尾沒有換行，儲存會補上一個。",
  finalNewlineNoticeRemove: "該檔案末尾有換行，儲存會去掉它。",
  bomHint: "位元組順序標記將按檔案原有狀態原樣寫回。",
  noticeMixed: "該檔案同時使用多種行尾，文本編輯器無法保留這種混用。任何儲存都會重寫該檔案的每一行行尾。",
  externalHint: "用於內聯編輯器無法開啟的檔案，或需要在應用外編輯時。",
  loading: "正在讀取檔案…",
  retry: "重試",
  hide: "返回 Diff",
  pendingSize: "待儲存文本：{{size}}",
  refuseNotText: "該檔案不是文本，編輯器無法開啟。",
  refuseNotUtf8: "該檔案不是 UTF-8，編輯器無法開啟。",
  refuseTooLarge: "該檔案為 {{bytes}}，內聯編輯器最多開啟 {{maxBytes}}。",
  refuseLoneCr: "該檔案的行尾是單個回車，編輯器無法開啟。",
  refuseNotFile: "該路徑不是檔案，沒有可編輯的內容。",
  refuseStale: "該檔案在開啟後被磁碟上的改動更新，因此未覆蓋任何內容。",
  refuseLoneBreak: "文本中存在僅由一個回車構成的換行，git 不把它算作換行。",
  refuseNothingToWrite: "沒有可寫入的內容：空檔案不可能同時以換行結尾。",
  stepExternal: "改為在外部編輯器中開啟。",
  stepReload: "重新載入該檔案以繼續編輯較新的內容。",
  stepTerminator: "請在上方選擇一種行尾風格後再儲存。",
  reload: "從磁碟重新載入",
  reloadTitle: "重新載入此檔案？",
  reloadBody: "重新載入會顯示磁碟上的當前內容，並替換編輯器中的文本。",
  reloadOk: "重新載入",
  discardTitle: "放棄更改？",
  discardBody: "編輯器中的文本尚未寫入檔案。",
  discardOk: "放棄",
  discardOneTitle: "放棄 {{path}} 中的更改？",
  discardOneBody: "關閉該標籤會丟棄尚未寫入檔案的文本。",
  discardManyTitle_other: "放棄 {{count}} 個未儲存的檔案？",
  discardManyBody: "關閉這些標籤會丟棄尚未寫入的文本：{{paths}}。",
  discardMore_other: "以及另外 {{count}} 個",
  blockRepoDirty: "請先逐個關閉含有未儲存檔案的標籤。",
  blockUnavailable: "該檔案當前未開啟編輯。",
  blockNotLoaded: "該檔案未能讀取，因此沒有可儲存的內容。",
  blockNothingChanged: "自讀取該檔案後沒有任何改動。",
  blockBusy: "已有讀取或儲存正在進行。",
  blockNotWorktree: "該 Diff 顯示的是已提交或已暫存內容，不是工作區檔案。",
  blockStageWhileDirty: "該檔案在編輯器中有未儲存的更改，請先儲存再暫存。",
  blockRevertWhileDirty: "該檔案在編輯器中有未儲存的更改。還原會重寫磁碟上的檔案，請先儲存或丟棄這些更改。",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const inlineEdit_jaJP = {
  title: "ファイルを編集",
  hint: "作業ツリーのこのファイルに保存します。下記で変更しない限り、行末と末尾の改行はファイルの現状を維持します。",
  save: "ファイルを保存",
  saved: "ファイルを書き込みました（{{size}}）",
  dirty: "未保存の変更",
  createHint: "このファイルはまだ存在しません。保存すると作成されます。",
  factEndings: "行末",
  factLines: "行数",
  factLinesSaved: "保存時の行数",
  factBom: "バイト順マーク",
  factBomYes: "あり",
  factSize: "サイズ",
  factSizeSaved: "保存時のサイズ",
  factState: "状態",
  factMissing: "まだ作成されていません",
  terminatorLabel: "保存する行末",
  terminatorKeep: "ファイル自体の行末を維持",
  terminatorLf: "LF（Unix）",
  terminatorCrlf: "CRLF（Windows）",
  finalNewlineLabel: "最終行",
  finalNewlineKeep: "入力どおりに維持",
  finalNewlineAdd: "改行で終える",
  finalNewlineRemove: "改行を削除する",
  terminatorRewrites: "これはファイル内のすべての行の行末を書き換えます。",
  finalNewlineNoticeAdd: "ファイルは改行なしで終わっています。保存すると 1 つ追加されます。",
  finalNewlineNoticeRemove: "ファイルは改行で終わっています。保存すると削除されます。",
  bomHint: "バイト順マークはファイルの現状どおりに書き戻されます。",
  noticeMixed: "このファイルは複数の種類の行末を使っているため、テキストエディターでは保持できません。保存するとすべての行末が書き換えられます。",
  externalHint: "インラインエディターが開かないファイル、またはこのアプリ外で編集する場合に使います。",
  loading: "ファイルを読み込んでいます…",
  retry: "再試行",
  hide: "diff に戻る",
  pendingSize: "保存するテキスト: {{size}}",
  refuseNotText: "このファイルはテキストではないため、エディターで開けません。",
  refuseNotUtf8: "このファイルは UTF-8 ではないため、エディターで開けません。",
  refuseTooLarge: "このファイルは {{bytes}} あり、インラインエディターが開けるのは {{maxBytes}} までです。",
  refuseLoneCr: "このファイルは行末が単一のキャリッジ リターンで、エディターで開けません。",
  refuseNotFile: "このパスはファイルではないため、ここで編集するものがありません。",
  refuseStale: "このファイルは開いた後にディスク上で変化したため、上書きしませんでした。",
  refuseLoneBreak: "テキストに単一のキャリッジ リターンだけで作られた改行が含まれており、git はこれを 1 行として数えません。",
  refuseNothingToWrite: "書き込むものがありません: 空のファイルが改行で終わることはありません。",
  stepExternal: "代わりに外部エディターで開いてください。",
  stepReload: "ファイルを読み込み直して、新しい内容の編集を続けてください。",
  stepTerminator: "保存する行末スタイルを上から選んでください。",
  reload: "ディスクから読み込む",
  reloadTitle: "このファイルを読み込み直しますか？",
  reloadBody: "読み込み直すと現在のディスク上の内容を表示し、エディターのテキストを置き換えます。",
  reloadOk: "読み込む",
  discardTitle: "変更を破棄しますか？",
  discardBody: "エディターのテキストはファイルに保存されていません。",
  discardOk: "破棄",
  discardOneTitle: "{{path}} の変更を破棄しますか？",
  discardOneBody: "このタブを閉じると、ファイルに書き込んでいないテキストが破棄されます。",
  discardManyTitle_other: "{{count}} 個の未保存ファイルを破棄しますか？",
  discardManyBody: "これらのタブを閉じると、書き込んでいないテキストが破棄されます: {{paths}}。",
  discardMore_other: "ほか {{count}} 件",
  blockRepoDirty: "未保存ファイルのあるタブを 1 つずつ閉じてください。",
  blockUnavailable: "このファイルは編集のために開かれていません。",
  blockNotLoaded: "ファイルを読み込めなかったため、保存するものがありません。",
  blockNothingChanged: "ファイルを読み込んでから変更はありません。",
  blockBusy: "読み込みまたは保存がすでに実行中です。",
  blockNotWorktree: "この diff はコミット済みまたはステージ済みの内容を表示しており、作業ツリーのファイルではありません。",
  blockStageWhileDirty: "このファイルにはエディター内に未保存の変更があります。ステージする前に保存してください。",
  blockRevertWhileDirty: "このファイルにはエディター内に未保存の変更があります。revert はディスク上のファイルを書き換えるため、先に保存するか破棄してください。",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const inlineEdit_koKR = {
  title: "파일 편집",
  hint: "작업 트리의 이 파일에 저장합니다. 줄 바꿈과 마지막 줄 바꿈은 아래에서 바꾸지 않는 한 파일의 원래 상태를 유지합니다.",
  save: "파일 저장",
  saved: "파일에 씀({{size}})",
  dirty: "저장되지 않은 변경",
  createHint: "이 파일은 아직 없습니다. 저장하면 생성됩니다.",
  factEndings: "줄 바꿈",
  factLines: "줄 수",
  factLinesSaved: "저장 시 줄 수",
  factBom: "바이트 순서 표시",
  factBomYes: "있음",
  factSize: "크기",
  factSizeSaved: "저장 시 크기",
  factState: "상태",
  factMissing: "아직 생성되지 않음",
  terminatorLabel: "저장할 줄 바꿈",
  terminatorKeep: "파일 자체의 형식 유지",
  terminatorLf: "LF(Unix)",
  terminatorCrlf: "CRLF(Windows)",
  finalNewlineLabel: "마지막 줄",
  finalNewlineKeep: "입력한 대로 유지",
  finalNewlineAdd: "줄 바꿈으로 끝내기",
  finalNewlineRemove: "줄 바꿈 제거",
  terminatorRewrites: "이 선택은 파일의 모든 줄 줄 바꿈을 다시 씁니다.",
  finalNewlineNoticeAdd: "파일이 줄 바꿈 없이 끝나며, 저장 시 하나가 추가됩니다.",
  finalNewlineNoticeRemove: "파일이 줄 바꿈으로 끝나며, 저장 시 제거됩니다.",
  bomHint: "바이트 순서 표시는 파일의 상태를 그대로 다시 씁니다.",
  noticeMixed: "이 파일은 여러 종류의 줄 바꿈을 사용하며, 텍스트 편집기는 이를 그대로 유지할 수 없습니다. 어떤 저장이든 모든 줄 바꿈을 다시 씁니다.",
  externalHint: "인라인 편집기가 열지 않는 파일이나, 이 앱 밖에서 편집할 때 사용하십시오.",
  loading: "파일 읽는 중…",
  retry: "다시 시도",
  hide: "diff로 돌아가기",
  pendingSize: "저장할 텍스트: {{size}}",
  refuseNotText: "이 파일은 텍스트가 아니라 편집기가 열 수 없습니다.",
  refuseNotUtf8: "이 파일은 UTF-8이 아니라 편집기가 열 수 없습니다.",
  refuseTooLarge: "이 파일은 {{bytes}}이며 인라인 편집기는 {{maxBytes}}까지 엽니다.",
  refuseLoneCr: "이 파일은 줄을 단일 캐리지 리턴으로 종료하며 편집기는 열 수 없습니다.",
  refuseNotFile: "이 경로는 파일이 아니므로 편집할 것이 없습니다.",
  refuseStale: "연 이후 디스크에서 이 파일이 변경되었으므로 아무것도 덮어쓰지 않았습니다.",
  refuseLoneBreak: "텍스트에 git이 줄로 세지 않는 단일 캐리지 리턴 줄 바꿈이 포함되어 있습니다.",
  refuseNothingToWrite: "쓸 것이 없습니다: 빈 파일이 줄 바꿈으로 끝날 수는 없습니다.",
  stepExternal: "대신 외부 편집기에서 여십시오.",
  stepReload: "더 최신 내용을 계속 편집하려면 파일을 다시 불러오십시오.",
  stepTerminator: "저장하려면 위에서  바꿈 형식을 선택하십시오.",
  reload: "디스크에서 다시 불러오기",
  reloadTitle: "이 파일을 다시 불러올까요?",
  reloadBody: "다시 불러오면 지금 디스크에 있는 내용을 표시하고 편집기의 텍스트를 대체합니다.",
  reloadOk: "다시 불러오기",
  discardTitle: "변경을 버릴까요?",
  discardBody: "편집기의 텍스트가 파일에 저장되지 않았습니다.",
  discardOk: "버리기",
  discardOneTitle: "{{path}}의 변경을 버릴까요?",
  discardOneBody: "이 탭을 닫으면 파일에 쓰이지 않은 텍스트가 사라집니다.",
  discardManyTitle_other: "저장되지 않은 파일 {{count}}개의 변경을 버릴까요?",
  discardManyBody: "이 탭들을 닫으면 쓰이지 않은 텍스트가 사라집니다: {{paths}}.",
  discardMore_other: "외 {{count}}개",
  blockRepoDirty: "저장되지 않은 파일이 있는 탭을 먼저 하나씩 닫으십시오.",
  blockUnavailable: "이 파일은 편집용으로 열려 있지 않습니다.",
  blockNotLoaded: "파일을 읽을 수 없어 저장할 것이 없습니다.",
  blockNothingChanged: "파일을 읽은 뒤 변경된 것이 없습니다.",
  blockBusy: "읽기 또는 저장이 이미 실행 중입니다.",
  blockNotWorktree: "이 diff는 작업 트리 파일이 아니라 커밋되거나 스테이징된 내용을 표시합니다.",
  blockStageWhileDirty: "이 파일은 편집기에 저장되지 않은 변경이 있습니다. 스테이징 전에 저장하십시오.",
  blockRevertWhileDirty: "이 파일은 편집기에 저장되지 않은 변경이 있습니다. 되돌리기는 디스크의 파일을 다시 쓰므로 먼저 저장하거나 버리십시오.",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const inlineEdit_deDE = {
  title: "Datei bearbeiten",
  hint: "Speichert in diese Datei im Arbeitsverzeichnis. Zeilenenden und der abschließende Zeilenumbruch bleiben, wie die Datei sie hat, sofern Sie sie unten nicht ändern.",
  save: "Datei speichern",
  saved: "Datei geschrieben ({{size}})",
  dirty: "Nicht gespeicherte Änderungen",
  createHint: "Diese Datei existiert noch nicht. Speichern erzeugt sie.",
  factEndings: "Zeilenenden",
  factLines: "Zeilen",
  factLinesSaved: "Zeilen wie gespeichert",
  factBom: "Byte-Reihenfolge-Marke",
  factBomYes: "Vorhanden",
  factSize: "Größe",
  factSizeSaved: "Größe wie gespeichert",
  factState: "Zustand",
  factMissing: "Noch nicht erstellt",
  terminatorLabel: "Zu speichernde Zeilenenden",
  terminatorKeep: "Die eigenen der Datei behalten",
  terminatorLf: "LF (Unix)",
  terminatorCrlf: "CRLF (Windows)",
  finalNewlineLabel: "Letzte Zeile",
  finalNewlineKeep: "So behalten, wie eingegeben",
  finalNewlineAdd: "Mit Zeilenumbruch enden",
  finalNewlineRemove: "Den Zeilenumbruch entfernen",
  terminatorRewrites: "Dadurch werden die Zeilenenden jeder Zeile der Datei neu geschrieben.",
  finalNewlineNoticeAdd: "Die Datei endet ohne Zeilenumbruch; Speichern fügt einen hinzu.",
  finalNewlineNoticeRemove: "Die Datei endet mit einem Zeilenumbruch; Speichern entfernt ihn.",
  bomHint: "Die Byte-Reihenfolge-Marke wird genau so zurückgeschrieben, wie die Datei sie hat.",
  noticeMixed: "Diese Datei verwendet mehr als eine Art Zeilenende, was ein Texteditor nicht abbilden kann. Jedes Speichern schreibt alle Zeilenenden um.",
  externalHint: "Für Dateien, die der Inline-Editor nicht öffnet, oder zum Bearbeiten außerhalb dieser App.",
  loading: "Die Datei wird gelesen …",
  retry: "Erneut versuchen",
  hide: "Zurück zum Diff",
  pendingSize: "Zu speichernder Text: {{size}}",
  refuseNotText: "Diese Datei ist kein Text; der Editor kann sie nicht öffnen.",
  refuseNotUtf8: "Diese Datei ist kein UTF-8; der Editor kann sie nicht öffnen.",
  refuseTooLarge: "Diese Datei ist {{bytes}}, der Inline-Editor öffnet bis zu {{maxBytes}}.",
  refuseLoneCr: "Diese Datei beendet ihre Zeilen mit einem einzelnen Wagenrücklauf, den der Editor nicht öffnen kann.",
  refuseNotFile: "Dieser Pfad ist keine Datei; es gibt hier nichts zu bearbeiten.",
  refuseStale: "Diese Datei hat sich nach dem Öffnen auf der Platte geändert; nichts wurde überschrieben.",
  refuseLoneBreak: "Der Text enthält einen Zeilenumbruch aus einem einzelnen Wagenrücklauf, den git nicht als Zeile zählt.",
  refuseNothingToWrite: "Es gibt nichts zu schreiben: Eine leere Datei kann nicht zugleich mit einem Zeilenumbruch enden.",
  stepExternal: "Öffnen Sie sie stattdessen im externen Editor.",
  stepReload: "Laden Sie die Datei neu, um mit dem neueren Inhalt weiterzuarbeiten.",
  stepTerminator: "Wählen Sie oben ein Zeilenendenformat zum Speichern.",
  reload: "Von der Platte neu laden",
  reloadTitle: "Diese Datei neu laden?",
  reloadBody: "Neuladen zeigt, was jetzt auf der Platte ist, und ersetzt den Text im Editor.",
  reloadOk: "Neu laden",
  discardTitle: "Änderungen verwerfen?",
  discardBody: "Der Text im Editor wurde nicht in die Datei gespeichert.",
  discardOk: "Verwerfen",
  discardOneTitle: "Änderungen in {{path}} verwerfen?",
  discardOneBody: "Das Schließen dieses Tabs wirft Text weg, der nicht in die Datei geschrieben wurde.",
  discardManyTitle_one: "{{count}} nicht gespeicherte Datei verwerfen?",
  discardManyTitle_other: "{{count}} nicht gespeicherte Dateien verwerfen?",
  discardManyBody: "Das Schließen dieser Tabs wirft Text weg, der nicht geschrieben wurde: {{paths}}.",
  discardMore_one: "und {{count}} weitere",
  discardMore_other: "und {{count}} weitere",
  blockRepoDirty: "Schließen Sie zuerst die Tabs mit nicht gespeicherten Dateien, einzeln.",
  blockUnavailable: "Diese Datei ist nicht zur Bearbeitung geöffnet.",
  blockNotLoaded: "Die Datei konnte nicht gelesen werden; es gibt nichts zu speichern.",
  blockNothingChanged: "Seit dem Lesen der Datei hat sich nichts geändert.",
  blockBusy: "Ein Lese- oder Speichervorgang läuft bereits.",
  blockNotWorktree: "Dieser Diff zeigt committeten oder gestageden Inhalt, nicht die Datei im Arbeitsverzeichnis.",
  blockStageWhileDirty: "Diese Datei hat nicht gespeicherte Änderungen im Editor. Speichern Sie sie, bevor Sie stagen.",
  blockRevertWhileDirty: "Diese Datei hat nicht gespeicherte Änderungen im Editor. Ein Umkehren schreibt die Datei auf der Platte neu; speichern oder verwerfen Sie sie zuerst.",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const inlineEdit_frFR = {
  title: "Modifier le fichier",
  hint: "Enregistre dans ce fichier de l'arborescence de travail. Les fins de ligne et le saut de ligne final sont conservés tels que le fichier les a, sauf modification ci-dessous.",
  save: "Enregistrer le fichier",
  saved: "Fichier écrit ({{size}})",
  dirty: "Modifications non enregistrées",
  createHint: "Ce fichier n'existe pas encore. L'enregistrement le créera.",
  factEndings: "Fins de ligne",
  factLines: "Lignes",
  factLinesSaved: "Lignes telles qu'enregistrées",
  factBom: "Marque d'ordre des octets",
  factBomYes: "Présente",
  factSize: "Taille",
  factSizeSaved: "Taille telle qu'enregistrée",
  factState: "État",
  factMissing: "Pas encore créé",
  terminatorLabel: "Fins de ligne à enregistrer",
  terminatorKeep: "Garder celles du fichier",
  terminatorLf: "LF (Unix)",
  terminatorCrlf: "CRLF (Windows)",
  finalNewlineLabel: "Dernière ligne",
  finalNewlineKeep: "Garder tel que saisi",
  finalNewlineAdd: "Terminer par un saut de ligne",
  finalNewlineRemove: "Retirer le saut de ligne",
  terminatorRewrites: "Cela réécrit la fin de ligne de toutes les lignes du fichier.",
  finalNewlineNoticeAdd: "Le fichier se termine sans saut de ligne ; l'enregistrement en ajoutera un.",
  finalNewlineNoticeRemove: "Le fichier se termine par un saut de ligne ; l'enregistrement le retirera.",
  bomHint: "La marque d'ordre des octets est réécrite exactement comme le fichier la porte.",
  noticeMixed: "Ce fichier utilise plusieurs sortes de fins de ligne, ce qu'un éditeur de texte ne peut pas contenir. Tout enregistrement réécrit toutes ses fins de ligne.",
  externalHint: "Pour les fichiers que l'éditeur en ligne n'ouvrira pas, ou pour modifier hors de cette application.",
  loading: "Lecture du fichier…",
  retry: "Réessayer",
  hide: "Retour au diff",
  pendingSize: "Texte à enregistrer : {{size}}",
  refuseNotText: "Ce fichier n'est pas du texte ; l'éditeur ne peut donc pas l'ouvrir.",
  refuseNotUtf8: "Ce fichier n'est pas en UTF-8 ; l'éditeur ne peut donc pas l'ouvrir.",
  refuseTooLarge: "Ce fichier fait {{bytes}} et l'éditeur en ligne ouvre jusqu'à {{maxBytes}}.",
  refuseLoneCr: "Ce fichier termine ses lignes par un seul retour chariot ; l'éditeur ne peut donc pas l'ouvrir.",
  refuseNotFile: "Ce chemin n'est pas un fichier ; il n'y a donc rien à modifier ici.",
  refuseStale: "Ce fichier a changé sur disque après son ouverture ; rien n'a donc été écrasé.",
  refuseLoneBreak: "Le texte contient un saut de ligne fait d'un seul retour chariot, que git ne compte pas comme une ligne.",
  refuseNothingToWrite: "Il n'y a rien à écrire : un fichier vide ne peut pas aussi finir par un saut de ligne.",
  stepExternal: "Ouvrez-le plutôt dans l'éditeur externe.",
  stepReload: "Rechargez le fichier pour continuer à modifier le contenu le plus récent.",
  stepTerminator: "Choisissez un style de fin de ligne ci-dessus pour enregistrer.",
  reload: "Recharger depuis le disque",
  reloadTitle: "Recharger ce fichier ?",
  reloadBody: "Recharger affiche ce qui est sur disque maintenant et remplace le texte dans l'éditeur.",
  reloadOk: "Recharger",
  discardTitle: "Écarter les modifications ?",
  discardBody: "Le texte de l'éditeur n'a pas été enregistré dans le fichier.",
  discardOk: "Écarter",
  discardOneTitle: "Écarter les modifications de {{path}} ?",
  discardOneBody: "Fermer cet onglet jette un texte qui n'a pas été écrit dans le fichier.",
  discardManyTitle_one: "Écarter {{count}} fichier non enregistré ?",
  discardManyTitle_other: "Écarter {{count}} fichiers non enregistrés ?",
  discardManyBody: "Fermer ces onglets jette des textes qui n'ont pas été écrits : {{paths}}.",
  discardMore_one: "et {{count}} de plus",
  discardMore_other: "et {{count}} de plus",
  blockRepoDirty: "Fermez d'abord, un par un, les onglets avec des fichiers non enregistrés.",
  blockUnavailable: "Ce fichier n'est pas ouvert en modification.",
  blockNotLoaded: "Le fichier n'a pas pu être lu ; il n'y a donc rien à enregistrer.",
  blockNothingChanged: "Rien n'a changé depuis la lecture du fichier.",
  blockBusy: "Une lecture ou un enregistrement tourne déjà.",
  blockNotWorktree: "Ce diff montre un contenu validé ou préparé, pas le fichier de l'arborescence de travail.",
  blockStageWhileDirty: "Ce fichier a des modifications non enregistrées dans l'éditeur. Enregistrez-les avant de préparer.",
  blockRevertWhileDirty: "Ce fichier a des modifications non enregistrées dans l'éditeur. Un rétablissement réécrit le fichier sur disque ; enregistrez-les ou écartez-les d'abord.",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const inlineEdit_esES = {
  title: "Editar archivo",
  hint: "Guarda en este archivo del árbol de trabajo. Los finales de línea y el salto final se conservan como los tiene el archivo salvo que los cambie abajo.",
  save: "Guardar archivo",
  saved: "Archivo escrito ({{size}})",
  dirty: "Cambios sin guardar",
  createHint: "Este archivo todavía no existe. Guardarlo lo crea.",
  factEndings: "Finales de línea",
  factLines: "Líneas",
  factLinesSaved: "Líneas tal como se guardaron",
  factBom: "Marca de orden de bytes",
  factBomYes: "Presente",
  factSize: "Tamaño",
  factSizeSaved: "Tamaño tal como se guardó",
  factState: "Estado",
  factMissing: "Aún no creado",
  terminatorLabel: "Finales de línea al guardar",
  terminatorKeep: "Conservar los del archivo",
  terminatorLf: "LF (Unix)",
  terminatorCrlf: "CRLF (Windows)",
  finalNewlineLabel: "Última línea",
  finalNewlineKeep: "Conservar como se escribió",
  finalNewlineAdd: "Terminar con un salto de línea",
  finalNewlineRemove: "Quitar el salto de línea",
  terminatorRewrites: "Esto reescribe los finales de línea de todas las líneas del archivo.",
  finalNewlineNoticeAdd: "El archivo termina sin salto de línea; al guardar se añade uno.",
  finalNewlineNoticeRemove: "El archivo termina con un salto de línea; al guardar se quita.",
  bomHint: "La marca de orden de bytes se escribe exactamente como la tiene el archivo.",
  noticeMixed: "Este archivo usa más de un tipo de final de línea, algo que un editor de texto no puede mantener. Cualquier guardado reescribe todos sus finales de línea.",
  externalHint: "Para archivos que el editor en línea no abre, o para editar fuera de esta aplicación.",
  loading: "Leyendo el archivo…",
  retry: "Intentarlo de nuevo",
  hide: "Volver al diff",
  pendingSize: "Texto que guardar: {{size}}",
  refuseNotText: "Este archivo no es texto, por lo que el editor no puede abrirlo.",
  refuseNotUtf8: "Este archivo no es UTF-8, por lo que el editor no puede abrirlo.",
  refuseTooLarge: "Este archivo ocupa {{bytes}} y el editor en línea abre hasta {{maxBytes}}.",
  refuseLoneCr: "Este archivo termina sus líneas con un solo retorno de carro, que el editor no puede abrir.",
  refuseNotFile: "Esta ruta no es un archivo, por lo que no hay nada que editar aquí.",
  refuseStale: "Este archivo cambió en el disco después de abrirse, por lo que no se sobrescribió nada.",
  refuseLoneBreak: "El texto contiene un salto de línea formado por un solo retorno de carro, que git no cuenta como línea.",
  refuseNothingToWrite: "No hay nada que escribir: un archivo vacío no puede terminar además con un salto de línea.",
  stepExternal: "Ábralo en su lugar en el editor externo.",
  stepReload: "Vuelva a cargar el archivo para seguir editando el contenido más nuevo.",
  stepTerminator: "Elija arriba un estilo de final de línea para guardar.",
  reload: "Volver a cargar desde el disco",
  reloadTitle: "¿Volver a cargar este archivo?",
  reloadBody: "Volver a cargar muestra lo que hay en el disco ahora y sustituye el texto del editor.",
  reloadOk: "Volver a cargar",
  discardTitle: "¿Descartar los cambios?",
  discardBody: "El texto del editor no se ha guardado en el archivo.",
  discardOk: "Descartar",
  discardOneTitle: "¿Descartar los cambios en {{path}}?",
  discardOneBody: "Cerrar esta pestaña descarta texto que no se ha escrito en el archivo.",
  discardManyTitle_one: "¿Descartar {{count}} archivo sin guardar?",
  discardManyTitle_other: "¿Descartar {{count}} archivos sin guardar?",
  discardManyBody: "Cerrar estas pestañas descarta texto que no se ha escrito: {{paths}}.",
  discardMore_one: "y {{count}} más",
  discardMore_other: "y {{count}} más",
  blockRepoDirty: "Cierre primero, una a una, las pestañas con archivos sin guardar.",
  blockUnavailable: "Este archivo no está abierto para edición.",
  blockNotLoaded: "El archivo no pudo leerse, por lo que no hay nada que guardar.",
  blockNothingChanged: "No ha cambiado nada desde que se leyó el archivo.",
  blockBusy: "Ya se está ejecutando una lectura o un guardado.",
  blockNotWorktree: "Este diff muestra contenido confirmado o preparado, no el archivo del árbol de trabajo.",
  blockStageWhileDirty: "Este archivo tiene cambios sin guardar en el editor. Guárdelos antes de llevarlo al área de preparación.",
  blockRevertWhileDirty: "Este archivo tiene cambios sin guardar en el editor. Un revert reescribe el archivo en el disco, así que guárdelos o descártelos primero.",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const inlineEdit_ruRU = {
  title: "Редактировать файл",
  hint: "Сохраняет в этот файл в рабочем дереве. Переводы строк и завершающий перевод строки сохраняются как в файле, если вы не измените их ниже.",
  save: "Сохранить файл",
  saved: "Файл записан ({{size}})",
  dirty: "Сохранение не выполнено",
  createHint: "Этого файла ещё нет. Сохранение создаст его.",
  factEndings: "Переводы строк",
  factLines: "Строк",
  factLinesSaved: "Строк в сохранённом виде",
  factBom: "Марка порядка байт",
  factBomYes: "Присутствует",
  factSize: "Размер",
  factSizeSaved: "Размер в сохранённом виде",
  factState: "Состояние",
  factMissing: "Ещё не создан",
  terminatorLabel: "Переводы строк для сохранения",
  terminatorKeep: "Как у самого файла",
  terminatorLf: "LF (Unix)",
  terminatorCrlf: "CRLF (Windows)",
  finalNewlineLabel: "Последняя строка",
  finalNewlineKeep: "Как введено",
  finalNewlineAdd: "Закончить переводом строки",
  finalNewlineRemove: "Убрать перевод строки",
  terminatorRewrites: "Это перепишет переводы строк каждой строки файла.",
  finalNewlineNoticeAdd: "Файл заканчивается без перевода строки; сохранение добавит его.",
  finalNewlineNoticeRemove: "Файл заканчивается переводом строки; сохранение уберёт его.",
  bomHint: "Марка порядка байт записывается обратно ровно как в файле.",
  noticeMixed: "В этом файле используется более одного вида переводов строк, что текстовый редактор удержать не может. Любое сохранение перепишет перевод строки каждой строки.",
  externalHint: "Для файлов, которые встроенный редактор не откроет, или для редактирования вне этого приложения.",
  loading: "Чтение файла…",
  retry: "Повторить попытку",
  hide: "Назад к diff",
  pendingSize: "Текст для сохранения: {{size}}",
  refuseNotText: "Этот файл не является текстом, поэтому редактор не может его открыть.",
  refuseNotUtf8: "Этот файл не в кодировке UTF-8, поэтому редактор не может его открыть.",
  refuseTooLarge: "Размер этого файла {{bytes}}, а встроенный редактор открывает файлы не более {{maxBytes}}.",
  refuseLoneCr: "Строки этого файла заканчиваются одиночным возвратом каретки, который редактор не может открыть.",
  refuseNotFile: "Этот путь не является файлом, поэтому здесь нечего редактировать.",
  refuseStale: "Этот файл изменился на диске после открытия, поэтому ничего не было перезаписано.",
  refuseLoneBreak: "Текст содержит перевод строки из одиночного возврата каретки, который git не считает строкой.",
  refuseNothingToWrite: "Записывать нечего: пустой файл не может также заканчиваться переводом строки.",
  stepExternal: "Откройте его во внешнем редакторе.",
  stepReload: "Перезагрузите файл, чтобы продолжить работу с более свежим содержимым.",
  stepTerminator: "Выберите стиль переводов строк выше, чтобы сохранить.",
  reload: "Перезагрузить с диска",
  reloadTitle: "Перезагрузить этот файл?",
  reloadBody: "Перезагрузка покажет то, что сейчас на диске, и заменит текст в редакторе.",
  reloadOk: "Перезагрузить",
  discardTitle: "Отменить изменения?",
  discardBody: "Текст в редакторе не сохранён в файл.",
  discardOk: "Отменить изменения",
  discardOneTitle: "Отменить изменения в {{path}}?",
  discardOneBody: "Закрытие этой вкладки выбросит текст, который не был записан в файл.",
  discardManyTitle_one: "Отменить изменения в {{count}} несохранённом файле?",
  discardManyTitle_few: "Отменить изменения в {{count}} несохранённых файлах?",
  discardManyTitle_many: "Отменить изменения в {{count}} несохранённых файлах?",
  discardManyTitle_other: "Отменить изменения в {{count}} несохранённых файлах?",
  discardManyBody: "Закрытие этих вкладок выбросит текст, который не был записан: {{paths}}.",
  discardMore_one: "и ещё {{count}}",
  discardMore_few: "и ещё {{count}}",
  discardMore_many: "и ещё {{count}}",
  discardMore_other: "и ещё {{count}}",
  blockRepoDirty: "Сначала закройте по очереди вкладки с несохранёнными файлами.",
  blockUnavailable: "Этот файл не открыт для редактирования.",
  blockNotLoaded: "Файл не удалось прочитать, поэтому сохранять нечего.",
  blockNothingChanged: "С момента чтения файла ничего не изменилось.",
  blockBusy: "Чтение или сохранение уже выполняется.",
  blockNotWorktree: "Этот diff показывает закоммиченное или находящееся в индексе содержимое, а не файл рабочего дерева.",
  blockStageWhileDirty: "У этого файла есть несохранённые изменения в редакторе. Сохраните их перед добавлением в индекс.",
  blockRevertWhileDirty: "У этого файла есть несохранённые изменения в редакторе. Revert перезапишет файл на диске, поэтому сначала сохраните или отмените их.",
};
