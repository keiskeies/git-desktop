/**
 * Copy for the `fileHistory` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const fileHistory_en = {
        title: 'File History — {{path}} · {{scope}}',
        loading: 'Loading file history…',
        failed: 'Could not load the file history',
        empty: 'No commits touch this file in {{scope}}',
        scopeTitle: 'Scope',
        scopeLabel: 'File history scope',
        scopeCurrentHead: 'Current HEAD',
        scopeCurrentHeadNamed: 'Current HEAD ({{branch}})',
        scopeLocal: 'Local · {{name}}',
        scopeRemote: 'Remote · {{name}}',
        scopeTag: 'Tag · {{name}}',
        openHint: 'Click to select (Ctrl/Shift for two), double-click to open the diff',
        opened: 'Opened {{hash}} for this file',
        compare: 'Compare two revisions',
        compareOpened: 'Opened both revisions in diff tabs',
        pairLabel: 'Left {{left}} · Right {{right}}',
        swapSides: 'Swap left/right',
        selected: '{{count}} of 2 selected',
        // 「取得此版本」 (DESIGN.md 2.12). The button names the git verb, not the
        // consequence: the consequence is spelled out by the confirmation dialog,
        // and a scary button label trains users to click past warnings.
        take: 'Take this version',
        // Engine answered EmptySelection. Unreachable from this dialog (the button
        // needs exactly one selected commit) but the engine still answers, and a
        // button click deserves a sentence rather than silence.
        takeEmpty: 'Select one commit to take its version of this file',
        // Confirmation title. Asks the real question (local work is at stake) and
        // leads with the hash so the row the user clicked stays identifiable.
        takeConfirmTitle: 'Replace local work with {{hash}}?',
        // One row per at-risk path, capped by the engine. Says what happens to the
        // user's own edits, because "blocked" alone does not say they lose them.
        takeRiskLead: 'These files have local changes the restore would replace:',
        // Truncation tail (D34 honesty): the engine's `truncated` flag forces this
        // so a capped list never reads as the full set.
        takeMore_one: 'and {{count}} more file',
        takeMore_other: 'and {{count}} more files',
        // Creates get the count, not the list: bringing a file back is
        // non-destructive, so listing it would dilute the risk list that *is* the
        // yes/no question the dialog asks.
        takeCreates_one: '{{count}} of them does not exist yet and will appear.',
        takeCreates_other: '{{count}} of them do not exist yet and will appear.',
        // The stash promise behind 「保留副本并继续」. Names where the copy lands,
        // because a safety net the user cannot find afterwards is not one.
        takeStashNote:
          'Continuing first parks those changes in a stash entry, which you can open again in the Stash panel.',
        // Second button of the confirmation: the literal contract of re-sending the
        // identical request with permission granted, stated as what it does.
        takeConfirmOk: 'Keep a copy and continue',
        // Success toast; `count` is the engine's plan number, never a UI-side guess.
        takeDone_one: 'Took back {{count}} file',
        takeDone_other: 'Took back {{count}} files',
        // Printed under the list when the engine's answer continues past the page
        // (DESIGN.md 4.5). `{{count}}` is the depth that was asked for — the
        // `HISTORY_PAGE_SIZE` the dialog dispatched, not a length read off the
        // answer — which is why the sentence can name a number at all: the list is
        // exactly that deep, and this line is the only place the cut becomes visible
        // (`.tmp/r78-wire.log`, `has_more`). Same shape as `sync.pushPreviewMore`.
        truncated_one: 'Only the newest {{count}} commit is listed',
        truncated_other: 'Only the newest {{count}} commits are listed',
      };

export const fileHistory_zh = {
        title: '文件历史 — {{path}} · {{scope}}',
        loading: '正在加载文件历史…',
        failed: '无法加载文件历史',
        empty: '{{scope}}中没有提交涉及该文件',
        scopeTitle: '范围',
        scopeLabel: '文件历史范围',
        scopeCurrentHead: '当前 HEAD',
        scopeCurrentHeadNamed: '当前 HEAD（{{branch}}）',
        scopeLocal: '本地 · {{name}}',
        scopeRemote: '远程 · {{name}}',
        scopeTag: '标签 · {{name}}',
        openHint: '单击选择（Ctrl/Shift 选两个），双击打开 Diff',
        opened: '已打开该文件的 {{hash}}',
        compare: '比较两个版本',
        compareOpened: '已在新标签中打开两个版本',
        pairLabel: '左 {{left}} · 右 {{right}}',
        swapSides: '交换左右',
        selected: '已选 {{count}}/2',
        // 与英文侧同理：按钮只说动作，后果交给确认弹窗，避免吓阻式标签。
        take: '取得此版本',
        // 引擎的 EmptySelection 应答文案；本弹窗内按钮需单选才可用，但点击必须有话。
        takeEmpty: '请先选中一个提交，再取回它对应该文件的版本',
        // 确认弹窗标题：直接点出代价（本地改动被替换）并带上所选提交的短哈希。
        takeConfirmTitle: '用 {{hash}} 替换本地改动？',
        // 风险行引导句：说清「这些是你自己写的改动」。
        takeRiskLead: '以下文件存在本地改动，取回会将其覆盖：',
        // 截断尾巴（D34）：引擎 truncated 时必须出现，防止读者以为列表是全部。
        takeMore_one: '等 {{count}} 个文件',
        takeMore_other: '等 {{count}} 个文件',
        // 与英文侧同理：新建/找回的文件只报数量不列清单，避免稀释真正的风险决策。
        takeCreates_one: '其中 {{count}} 个文件当前不存在，取回后将出现。',
        takeCreates_other: '其中 {{count}} 个文件当前不存在，取回后将出现。',
        // 「保留副本并继续」背后的储藏承诺，并说明去哪找回。
        takeStashNote: '继续前会先把这些改动存入一条储藏（stash），可在储藏面板再次取回。',
        // 第二按钮字面即其契约：原请求带授权重发。
        takeConfirmOk: '保留副本并继续',
        // 成功提示：数字来自引擎计划，不是 UI 自己数的。
        takeDone_one: '已取回 {{count}} 个文件',
        takeDone_other: '已取回 {{count}} 个文件',
        // 与英文侧同理：引擎说历史还在往下走时，列表下方必须报出这页的深度。
        truncated_one: '仅列出最新的 {{count}} 个提交',
        truncated_other: '仅列出最新的 {{count}} 个提交',
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const fileHistory_zhTW = {
  title: "檔案歷史 — {{path}} · {{scope}}",
  loading: "正在載入檔案歷史…",
  failed: "無法載入檔案歷史",
  empty: "{{scope}}中沒有提交涉及該檔案",
  scopeTitle: "範圍",
  scopeLabel: "檔案歷史範圍",
  scopeCurrentHead: "目前的 HEAD",
  scopeCurrentHeadNamed: "目前的 HEAD（{{branch}}）",
  scopeLocal: "本機 · {{name}}",
  scopeRemote: "遠端 · {{name}}",
  scopeTag: "標籤 · {{name}}",
  openHint: "單擊選擇（Ctrl/Shift 選兩個），雙擊開啟 Diff",
  opened: "已開啟該檔案的 {{hash}}",
  compare: "比較兩個版本",
  compareOpened: "已在新標籤中開啟兩個版本",
  pairLabel: "左 {{left}} · 右 {{right}}",
  swapSides: "交換左右",
  selected: "已選 {{count}}/2",
  take: "取得此版本",
  takeEmpty: "請先選中一個提交，再取回它對應該檔案的版本",
  takeConfirmTitle: "用 {{hash}} 替換本地改動？",
  takeRiskLead: "以下檔案存在本地改動，取回會將其覆蓋：",
  takeMore_other: "等 {{count}} 個檔案",
  takeCreates_other: "其中 {{count}} 個檔案當前不存在，取回後將出現。",
  takeStashNote: "繼續前會先把這些改動存入一條贮藏（stash），可在贮藏面板再次取回。",
  takeConfirmOk: "保留副本並繼續",
  takeDone_other: "已取回 {{count}} 個檔案",
  truncated_other: "僅列出最新的 {{count}} 個提交",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const fileHistory_jaJP = {
  title: "ファイル履歴 — {{path}} · {{scope}}",
  loading: "ファイル履歴を読み込んでいます…",
  failed: "ファイル履歴を読み込めませんでした",
  empty: "{{scope}}にこのファイルに関わるコミットはありません",
  scopeTitle: "範囲",
  scopeLabel: "ファイル履歴の範囲",
  scopeCurrentHead: "現在の HEAD",
  scopeCurrentHeadNamed: "現在の HEAD（{{branch}}）",
  scopeLocal: "ローカル · {{name}}",
  scopeRemote: "リモート · {{name}}",
  scopeTag: "タグ · {{name}}",
  openHint: "クリックで選択（Ctrl/Shift で 2 つ選択）、ダブルクリックで diff を開きます",
  opened: "このファイルの {{hash}} を開きました",
  compare: "2 つのリビジョンを比較",
  compareOpened: "両方のリビジョンを diff タブで開きました",
  pairLabel: "左 {{left}} · 右 {{right}}",
  swapSides: "左右を入れ替える",
  selected: "{{count}} / 2 選択済み",
  take: "このバージョンを取得",
  takeEmpty: "コミットを 1 つ選択すると、そのコミットでのこのファイルのバージョンを取得できます",
  takeConfirmTitle: "ローカルの変更を {{hash}} で置き換えますか？",
  takeRiskLead: "次のファイルには、復元で置き換えられるローカルの変更があります：",
  takeMore_other: "ほか {{count}} 個のファイル",
  takeCreates_other: "うち {{count}} 個のファイルはまだ存在せず、取得すると表示されます。",
  takeStashNote: "続行する前に、これらの変更をスタッシュに退避します。スタッシュ パネルでいつでも取り戻せます。",
  takeConfirmOk: "コピーを残して続行",
  takeDone_other: "{{count}} 個のファイルを取り戻しました",
  truncated_other: "最新の {{count}} 件のコミットのみ表示しています",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const fileHistory_koKR = {
  title: "파일 이력 — {{path}} · {{scope}}",
  loading: "파일 이력 불러오는 중…",
  failed: "파일 이력을 불러올 수 없습니다",
  empty: "{{scope}}에 이 파일을 건드린 커밋이 없습니다",
  scopeTitle: "범위",
  scopeLabel: "파일 이력 범위",
  scopeCurrentHead: "현재 HEAD",
  scopeCurrentHeadNamed: "현재 HEAD ({{branch}})",
  scopeLocal: "로컬 · {{name}}",
  scopeRemote: "원격 · {{name}}",
  scopeTag: "태그 · {{name}}",
  openHint: "클릭하여 선택(두 개 선택 시 Ctrl/Shift), 더블클릭하여 diff 열기",
  opened: "이 파일의 {{hash}}을(를) 열었습니다",
  compare: "두 리비전 비교",
  compareOpened: "두 리비전을 diff 탭에 열었습니다",
  pairLabel: "왼쪽 {{left}} · 오른쪽 {{right}}",
  swapSides: "왼쪽/오른쪽 swap",
  selected: "{{count}}/2개 선택됨",
  take: "이 버전 가져오기",
  takeEmpty: "가져올 이 파일의 버전이 있는 커밋을 하나 선택하십시오",
  takeConfirmTitle: "로컬 작업을 {{hash}} 버전으로 교체할까요?",
  takeRiskLead: "복원이 대체할 로컬 변경사항이 있는 파일:",
  takeMore_other: "외 {{count}}개 파일",
  takeCreates_other: "그중 {{count}}개는 아직 존재하지 않으며 새로 생성됩니다.",
  takeStashNote: "계속하면 먼저 해당 변경사항을 스태시 항목에 보관하며, 스태시 패널에서 다시 열 수 있습니다.",
  takeConfirmOk: "사본을 보관하고 계속",
  takeDone_other: "파일 {{count}}개를 가져왔습니다",
  truncated_other: "최신 커밋 {{count}}개만 표시됩니다",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const fileHistory_deDE = {
  title: "Dateiverlauf – {{path}} · {{scope}}",
  loading: "Dateiverlauf wird geladen …",
  failed: "Der Dateiverlauf konnte nicht geladen werden",
  empty: "Kein Commit betrifft diese Datei in {{scope}}",
  scopeTitle: "Bereich",
  scopeLabel: "Dateiverlauf-Bereich",
  scopeCurrentHead: "Aktueller HEAD",
  scopeCurrentHeadNamed: "Aktueller HEAD ({{branch}})",
  scopeLocal: "Lokal · {{name}}",
  scopeRemote: "Remote · {{name}}",
  scopeTag: "Tag · {{name}}",
  openHint: "Klicken zum Auswählen (Strg/Umschalt für zwei), Doppelklick zum Öffnen des Diffs",
  opened: "{{hash}} für diese Datei geöffnet",
  compare: "Zwei Revisionen vergleichen",
  compareOpened: "Beide Revisionen in Diff-Tabs geöffnet",
  pairLabel: "Links {{left}} · Rechts {{right}}",
  swapSides: "Links/rechts tauschen",
  selected: "{{count}} von 2 ausgewählt",
  take: "Diese Version übernehmen",
  takeEmpty: "Wählen Sie einen Commit aus, um dessen Version dieser Datei zu übernehmen",
  takeConfirmTitle: "Lokale Arbeit durch {{hash}} ersetzen?",
  takeRiskLead: "Diese Dateien haben lokale Änderungen, die der Wiederherstellungsvorgang ersetzen würde:",
  takeMore_one: "und {{count}} weitere Datei",
  takeMore_other: "und {{count}} weitere Dateien",
  takeCreates_one: "{{count}} davon existiert noch nicht und wird erscheinen.",
  takeCreates_other: "{{count}} davon existieren noch nicht und werden erscheinen.",
  takeStashNote: "Wenn Sie fortfahren, werden diese Änderungen zuerst in einem Stash-Eintrag geparkt, den Sie im Stash-Bereich wieder öffnen können.",
  takeConfirmOk: "Kopie aufbewahren und fortfahren",
  takeDone_one: "{{count}} Datei zurückgeholt",
  takeDone_other: "{{count}} Dateien zurückgeholt",
  truncated_one: "Nur der neueste {{count}} Commit ist aufgelistet",
  truncated_other: "Nur die neuesten {{count}} Commits sind aufgelistet",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const fileHistory_frFR = {
  title: "Historique du fichier — {{path}} · {{scope}}",
  loading: "Chargement de l'historique du fichier…",
  failed: "Impossible de charger l'historique du fichier",
  empty: "Aucun commit ne touche ce fichier dans {{scope}}",
  scopeTitle: "Portée",
  scopeLabel: "Portée de l'historique",
  scopeCurrentHead: "HEAD actuel",
  scopeCurrentHeadNamed: "HEAD actuel ({{branch}})",
  scopeLocal: "Local · {{name}}",
  scopeRemote: "Distant · {{name}}",
  scopeTag: "Étiquette · {{name}}",
  openHint: "Cliquez pour sélectionner (Ctrl/Maj pour deux), double-cliquez pour ouvrir le diff",
  opened: "{{hash}} ouvert pour ce fichier",
  compare: "Comparer deux révisions",
  compareOpened: "Les deux révisions ont été ouvertes dans des onglets de diff",
  pairLabel: "Gauche {{left}} · Droite {{right}}",
  swapSides: "Inverser gauche/droite",
  selected: "{{count}} sélectionnée(s) sur 2",
  take: "Conserver cette version",
  takeEmpty: "Sélectionnez un commit pour conserver sa version de ce fichier",
  takeConfirmTitle: "Remplacer le travail local par {{hash}} ?",
  takeRiskLead: "Ces fichiers ont des modifications locales que la restauration remplacerait :",
  takeMore_one: "et {{count}} fichier de plus",
  takeMore_other: "et {{count}} fichiers de plus",
  takeCreates_one: "{{count}} d'entre eux n'existe pas encore et apparaîtra.",
  takeCreates_other: "{{count}} d'entre eux n'existent pas encore et apparaîtront.",
  takeStashNote: "Si vous continuez, ces modifications sont d'abord placées dans une entrée stash, que vous pourrez rouvrir dans le panneau Stash.",
  takeConfirmOk: "Garder une copie et continuer",
  takeDone_one: "{{count}} fichier récupéré",
  takeDone_other: "{{count}} fichiers récupérés",
  truncated_one: "Seuls les {{count}} commit les plus récents sont listés",
  truncated_other: "Seuls les {{count}} commits les plus récents sont listés",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const fileHistory_esES = {
  title: "Historial del archivo — {{path}} · {{scope}}",
  loading: "Cargando el historial del archivo…",
  failed: "No se pudo cargar el historial del archivo",
  empty: "Ningún commit toca este archivo en {{scope}}",
  scopeTitle: "Ámbito",
  scopeLabel: "Ámbito del historial",
  scopeCurrentHead: "HEAD actual",
  scopeCurrentHeadNamed: "HEAD actual ({{branch}})",
  scopeLocal: "Local · {{name}}",
  scopeRemote: "Remoto · {{name}}",
  scopeTag: "Etiqueta · {{name}}",
  openHint: "Haga clic para seleccionar (Ctrl/Shift para dos), doble clic para abrir el diff",
  opened: "Se abrió {{hash}} para este archivo",
  compare: "Comparar dos revisiones",
  compareOpened: "Se abrieron ambas revisiones en pestañas de diff",
  pairLabel: "Izquierda {{left}} · Derecha {{right}}",
  swapSides: "Intercambiar izquierda/derecha",
  selected: "{{count}} de 2 seleccionadas",
  take: "Usar esta versión",
  takeEmpty: "Seleccione un commit para usar su versión de este archivo",
  takeConfirmTitle: "¿Sustituir el trabajo local por {{hash}}?",
  takeRiskLead: "Estos archivos tienen cambios locales que la restauración sustituiría:",
  takeMore_one: "y {{count}} archivo más",
  takeMore_other: "y {{count}} archivos más",
  takeCreates_one: "{{count}} de ellos aún no existe y aparecerá.",
  takeCreates_other: "{{count}} de ellos aún no existen y aparecerán.",
  takeStashNote: "Si continúa, primero se guardan esos cambios en una entrada de stash, que podrá volver a abrir en el panel de Stash.",
  takeConfirmOk: "Conservar una copia y continuar",
  takeDone_one: "Se recuperó {{count}} archivo",
  takeDone_other: "Se recuperaron {{count}} archivos",
  truncated_one: "Solo se muestran los {{count}} commits más recientes",
  truncated_other: "Solo se muestran los {{count}} commits más recientes",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const fileHistory_ruRU = {
  title: "История файла — {{path}} · {{scope}}",
  loading: "Загрузка истории файла…",
  failed: "Не удалось загрузить историю файла",
  empty: "В {{scope}} нет коммитов, затрагивающих этот файл",
  scopeTitle: "Область",
  scopeLabel: "Область истории файла",
  scopeCurrentHead: "Текущий HEAD",
  scopeCurrentHeadNamed: "Текущий HEAD ({{branch}})",
  scopeLocal: "Локальная · {{name}}",
  scopeRemote: "Удалённая · {{name}}",
  scopeTag: "Тег · {{name}}",
  openHint: "Щёлкните для выбора (Ctrl/Shift — для двух), двойной щелчок открывает diff",
  opened: "Открыт {{hash}} для этого файла",
  compare: "Сравнить две ревизии",
  compareOpened: "Обе ревизии открыты во вкладках diff",
  pairLabel: "Слева {{left}} · Справа {{right}}",
  swapSides: "Поменять местами",
  selected: "{{count}} из 2 выбрано",
  take: "Взять эту версию",
  takeEmpty: "Выберите один коммит, чтобы взять его версию этого файла",
  takeConfirmTitle: "Заменить локальную работу версией из {{hash}}?",
  takeRiskLead: "У этих файлов есть локальные изменения, которые восстановление заменит:",
  takeMore_one: "и ещё {{count}} файл",
  takeMore_few: "и ещё {{count}} файла",
  takeMore_many: "и ещё {{count}} файлов",
  takeMore_other: "и ещё {{count}} файлов",
  takeCreates_one: "{{count}} из них ещё не существует и появится.",
  takeCreates_few: "{{count}} из них ещё не существуют и появятся.",
  takeCreates_many: "{{count}} из них ещё не существуют и появятся.",
  takeCreates_other: "{{count}} из них ещё не существуют и появятся.",
  takeStashNote: "При продолжении эти изменения сначала помещаются в запись stash, которую можно снова открыть в панели Stash.",
  takeConfirmOk: "Сохранить копию и продолжить",
  takeDone_one: "Восстановлен {{count}} файл",
  takeDone_few: "Восстановлено {{count}} файла",
  takeDone_many: "Восстановлено {{count}} файлов",
  takeDone_other: "Восстановлено {{count}} файлов",
  truncated_one: "Перечислен только {{count}} самый свежий коммит",
  truncated_few: "Перечислены только {{count}} самых свежих коммита",
  truncated_many: "Перечислены только {{count}} самых свежих коммитов",
  truncated_other: "Перечислены только {{count}} самых свежих коммитов",
};
