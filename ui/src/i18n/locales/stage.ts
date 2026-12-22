/**
 * Copy for the `stage` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const stage_en = {
        // One key, three tiers: the engine mints this from `stage` (no paths),
        // `stageHunks` (no hunks) and `stageLines` (no lines), so the sentence
        // cannot name a unit — naming one would tell a line-selection user to
        // click hunk checkboxes. "Change" is the word the tree and the toolbar
        // already use for all three tiers (DESIGN.md 2.2 「变更」).
        nothing_selected: 'Select at least one change to stage',
        // E_STALE_SELECTION: the index moved between reading this diff and writing.
        // Reason and fix stay in two sentences — a user who reads only "refresh"
        // would otherwise never learn that the selection they made was not applied.
        // Shared by both directions (stage and unstage) because the projection is
        // one function; `direction` is logged, not shown, because the screen the
        // user is on already says which way they were writing.
        stale_selection:
          'The staged content changed since this diff was read, so the selected lines no longer match it. Refresh the diff and select again.',
        // E_WHITESPACE_DISPLAY_MISMATCH: the hunk positions on screen belong to the
        // partition the *display* setting produced, while an index write always
        // recomputes strictly (a whitespace-tolerant diff would move content the user
        // never selected). When leniency merges or hides a hunk the two partitions
        // disagree and the write refuses. Shared by both directions for the same
        // reason as `stale_selection`: the refusal is about the viewer, not the way the
        // user was writing. The copy names the fix as a verb, not as a menu label —
        // the option's label exists in the engine's own `WhitespaceStrategy::label()`
        // and in `diff.whitespace*`, and quoting it a third time would drift the moment
        // one of the two changes. It also states that nothing was written, because the
        // refusal happens before the patch is built: a user who reads only "select
        // again" cannot tell whether a partial write landed.
        whitespace_display_mismatch:
          'Ignoring whitespace hides part of the changes in this file, so the hunks on screen are not the hunks this write would use, and nothing was changed in the staging area. Turn off whitespace ignoring and select again.',
        // E_UNMERGED_PATH, minted by `stageHunks` and `unstageHunks` alike. One key
        // for both directions because the refusal is a fact about the path, not about
        // which way the user was writing: an unmerged path has three index stages and
        // therefore no single "current" side for either projection to walk. The
        // line tier refuses the same state with `unstage.conflicts_blocked`; this
        // sentence says what the file is and which action clears the way (2.10),
        // matching `staging.threeway.unmerged` in posture.
        unmerged_path:
          'This file still has conflicts to resolve, so the staging area holds three versions of it and no hunk can be moved in or out. Resolve the conflicts first.',
        // E_STAGE_BINARY, minted by `stageHunks` and `stageLines` alike — the two
        // stage lanes had no gate at all while both unstage lanes answered
        // `unstage.binary` (session.rs `require_projectable_content`). Direction
        // cannot be folded into one key here even though the *fact* is shared,
        // because the sentence's whole job is to name the action that does work and
        // that action differs by direction; `unstage.binary` stays where it is so
        // its wording is not edited out from under the unstage tests. No size in
        // the copy: the caps are Rust constants (LARGE_FILE_BYTES, BLOB_READ_LIMIT)
        // and the generic error path interpolates nothing.
        binary: 'This file is binary or too large to compare line by line. Stage the whole file instead.',
        // The UI-side first defence (lib/lineSelect.ts `pruneSelection`): some
        // selected lines lost their selectable position in a re-read, but the
        // rest still dispatch. `stale_selection` CANNOT be reused here — it
        // says the selection was NOT applied and demands a refresh, which
        // would be false while the surviving lines ARE being written. So this
        // key only reports the drop, and `{{count}}` is why it exists: an
        // uncounted notice lets the user believe the dropped lines were staged
        // too (task brief §3.3). `line(s)` follows `diff.stageHunksDone`'s
        // plural convention.
        lines_pruned: '{{count}} line(s) are no longer selectable after the file changed and left the selection',
      };

export const stage_zh = {
        nothing_selected: '请至少选择一个变更',
        stale_selection: '读取这份差异后索引内容已变化，所选行已与它不再对应。请刷新差异后重新选择。',
        // 与 en-US 同源：`stageHunks` 与 `unstageHunks` 共用一个键，因为拒绝的理由说的是这个
        // 文件本身，与写入方向无关——未合并路径在索引里有三份版本，两个方向的投影都没有可走的
        // 「当前」侧。行粒度对同一状态回 `unstage.conflicts_blocked`；这句话说明文件是什么形态、
        // 以及哪条路走得通（2.10），与 `staging.threeway.unmerged` 保持同一姿态。
        unmerged_path: '该文件仍有冲突待解决，暂存区里保存着它的三个版本，无法移入或移出任何变更块。请先解决冲突。',
        // 与 en-US 同源：`stageHunks`/`stageLines` 两条暂存道此前根本没有这道门，而两条取消暂存道
        // 都会回 `unstage.binary`（见 session.rs 的 `require_projectable_content`）。事实是同一个，
        // 键却不能合并：这句话的唯一职责是说清"哪条路走得通"，而可行的做法按方向相反。文案不写
        // 数值——上限是 Rust 常量（LARGE_FILE_BYTES、BLOB_READ_LIMIT），通用错误路径也不做插值。
        binary: '该文件是二进制或过大，无法逐行比较。请改为暂存整个文件。',
        // 与 en-US 同源：屏幕上的变更块编号来自「空白处理」这一显示设置切出的分块，而写入索引
        // 永远按严格差异重算（容忍空白的差异会挪动用户从未选中的内容，见 session.rs
        // `require_honest_hunk_partition`）。两边切法不一致时写入直接拒绝，方向无关，故两个方向
        // 共用一个键。文案把修复动作说成动词而不抄菜单名：该选项的名字已有两处权威来源
        // （Rust 的 `WhitespaceStrategy::label()` 与 `diff.whitespace*`），再抄第三份就等着漂移。
        // 同时明确「暂存区没有变化」——拒绝发生在补丁构造之前，只说「重新选择」的用户无法判断
        // 是否已写入了一半。修复动作只作描述、不抄选项名，理由同上。
        whitespace_display_mismatch:
          '当前的空白处理会隐藏该文件的部分变更，屏幕上的变更块与本次写入所依据的变更块并不一致，暂存区未发生任何变化。请把空白处理改为不忽略后重新选择。',
        // 与英文侧同源：这是 UI 侧的第一道防线（lib/lineSelect.ts 的 `pruneSelection`）——
        // 部分所选行在重读后失去可选位置，其余行照常派发。不能复用 `stale_selection`：
        // 它声明「未写入并要求刷新」，而此时确有内容正在写入，会撒谎。`{{count}}` 是它存在的理由：
        // 不报数量，用户会以为被丢掉的行也一起暂存了。`lines_pruned` 复用 diff 侧已有的「行」。
        lines_pruned: '文件变化后 {{count}} 行已不可选，已移出选择',
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const stage_zhTW = {
  nothing_selected: "請至少選擇一個變更",
  stale_selection: "讀取這份差異後索引內容已變化，所選行已與它不再對應。請重新整理差異後重新選擇。",
  whitespace_display_mismatch: "當前的空白處理會隱藏該檔案的部分變更，螢幕上的變更塊與本次寫入所依據的變更塊並不一致，暫存區未發生任何變化。請把空白處理改為不忽略後重新選擇。",
  unmerged_path: "該檔案仍有衝突待解決，暫存區裡儲存著它的三個版本，無法移入或移出任何變更塊。請先解決衝突。",
  binary: "該檔案是二進位制或過大，無法逐行比較。請改為暫存整個檔案。",
  lines_pruned: "檔案變化後 {{count}} 行已不可選，已移出選擇",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const stage_jaJP = {
  nothing_selected: "ステージングする変更を 1 つ以上選択してください",
  stale_selection: "この diff を読み込んでからインデックスの内容が変わったため、選択した行はもう一致していません。diff を更新してから再度選択してください。",
  whitespace_display_mismatch: "空白を無視しているためこのファイルの一部の変更が表示されておらず、画面にある hunk は今回の書き込みが使う hunk と一致しません。ステージング領域は変更されていません。空白の無視をオフにしてから再度選択してください。",
  unmerged_path: "このファイルにはまだ未解決の競合があるため、ステージング領域に 3 つのバージョンが保存されており、hunk を出し入れできません。先に競合を解決してください。",
  binary: "このファイルはバイナリ、または大きすぎて行単位で比較できません。ファイル全体をステージしてください。",
  lines_pruned: "ファイルが変化したため {{count}} 行は選択できなくなり、選択から外しました",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const stage_koKR = {
  nothing_selected: "스테이징할 변경사항을 하나 이상 선택하십시오",
  stale_selection: "이 diff를 읽은 뒤 스테이징된 내용이 변경되어 선택한 줄이 더 이상 일치하지 않습니다. diff를 새로고침하고 다시 선택하십시오.",
  whitespace_display_mismatch: "공백 무시 설정이 이 파일의 일부 변경사항을 숨기고 있어, 화면의 헝크가 이 쓰기가 사용할 헝크와 일치하지 않습니다. 스테이징 영역은 변경되지 않았습니다. 공백 무시를 끄고 다시 선택하십시오.",
  unmerged_path: "이 파일에는 아직 해결할 충돌이 있어 스테이징 영역에 세 가지 버전이 있고 어떤 헝크도 안팎으로 이동할 수 없습니다. 먼저 충돌을 해결하십시오.",
  binary: "이 파일은 바이너리이거나 너무 커서 줄 단위로 비교할 수 없습니다. 파일 전체를 스테이징하십시오.",
  lines_pruned: "파일이 변경되어 선택에서 벗어난 {{count}}줄은 더 이상 선택할 수 없습니다",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const stage_deDE = {
  nothing_selected: "Markieren Sie mindestens eine Änderung für das Staging",
  stale_selection: "Der Gestaged-Inhalt hat sich geändert, seit dieser Diff gelesen wurde, daher stimmen die markierten Zeilen nicht mehr damit überein. Aktualisieren Sie den Diff und wählen Sie erneut aus.",
  whitespace_display_mismatch: "Durch das Ignorieren von Leerzeichen werden Teile der Änderungen in dieser Datei ausgeblendet, daher sind die sichtbaren Hunks nicht die Hunks, die dieser Schreibvorgang verwenden würde, und im Staging-Bereich wurde nichts geändert. Deaktivieren Sie das Ignorieren von Leerzeichen und wählen Sie erneut aus.",
  unmerged_path: "Diese Datei hat noch Konflikte, die gelöst werden müssen, daher enthält der Staging-Bereich drei Versionen davon, und kein Hunk kann hinein- oder herausbewegt werden. Lösen Sie zuerst die Konflikte.",
  binary: "Diese Datei ist binär oder zu groß für einen zeilenweisen Vergleich. Stagen Sie stattdessen die gesamte Datei.",
  lines_pruned: "Nach der Änderung der Datei sind {{count}} Zeilen nicht mehr auswählbar und wurden aus der Auswahl entfernt",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const stage_frFR = {
  nothing_selected: "Sélectionnez au moins une modification à placer dans l'aire de préparation",
  stale_selection: "Le contenu préparé a changé depuis la lecture de ce diff, les lignes sélectionnées ne correspondent donc plus. Actualisez le diff et sélectionnez à nouveau.",
  whitespace_display_mismatch: "Ignorer les espaces masque une partie des modifications de ce fichier ; les hunks affichés à l'écran ne sont donc pas ceux qu'utiliserait cette écriture, et rien n'a été modifié dans l'aire de préparation. Désactivez l'ignorance des espaces et sélectionnez à nouveau.",
  unmerged_path: "Ce fichier a encore des conflits à résoudre ; l'aire de préparation contient donc trois versions de ce fichier et aucun hunk ne peut y entrer ni en sortir. Résolvez d'abord les conflits.",
  binary: "Ce fichier est binaire ou trop volumineux pour une comparaison ligne à ligne. Préparez plutôt le fichier entier.",
  lines_pruned: "{{count}} ligne(s) ne sont plus sélectionnables après la modification du fichier, qui a quitté la sélection",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const stage_esES = {
  nothing_selected: "Seleccione al menos un cambio para llevar al área de preparación",
  stale_selection: "El contenido preparado cambió desde que se leyó este diff, por lo que las líneas seleccionadas ya no coinciden con él. Actualice el diff y vuelva a seleccionar.",
  whitespace_display_mismatch: "Ignorar los espacios en blanco oculta parte de los cambios de este archivo, por lo que los hunks de la pantalla no son los hunks que usaría esta escritura, y no se cambió nada en el área de preparación. Desactive ignorar los espacios en blanco y vuelva a seleccionar.",
  unmerged_path: "Este archivo todavía tiene conflictos que resolver, por lo que el área de preparación contiene tres versiones suyas y ningún hunk puede entrar ni salir. Resuelva primero los conflictos.",
  binary: "Este archivo es binario o demasiado grande para compararlo línea a línea. Lleve el archivo completo al área de preparación.",
  lines_pruned: "{{count}} línea(s) dejaron de ser seleccionables después de que el archivo cambiara y las saliera de la selección",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const stage_ruRU = {
  nothing_selected: "Выберите хотя бы одно изменение для добавления в индекс",
  stale_selection: "Содержимое индекса изменилось с момента чтения этого diff, поэтому выбранные строки больше ему не соответствуют. Обновите diff и выберите заново.",
  whitespace_display_mismatch: "Игнорирование пробелов скрывает часть изменений в этом файле, поэтому блоки на экране — не те блоки, которые использует эта запись, и индекс не был изменён. Отключите игнорирование пробелов и выберите заново.",
  unmerged_path: "У этого файла всё ещё есть конфликты для разрешения, поэтому в индексе хранятся три его версии, и ни один блок нельзя перенести внутрь или наружу. Сначала разрешите конфликты.",
  binary: "Этот файл бинарный или слишком велик для построчного сравнения. Добавьте в индекс весь файл целиком.",
  lines_pruned: "После изменения файла {{count}} строк перестали быть доступными для выбора и исключены из выделения",
};
