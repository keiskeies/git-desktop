/**
 * Copy for the `console` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const console_en = {
        title: 'Git Console',
        history: 'History',
        placeholder: 'git status --short',
        run: 'Run',
        note: 'Runs git with an argument array (no shell). Destructive commands are your responsibility.',
        empty: 'Enter a git command',
        emptyOutput: 'No output yet.',
        loading: 'Loading…',
        // Context menu (DESIGN.md 2.12.7). Copy Command reuses context.copyCommand.
        copyOutput: 'Copy Output',
        clear: 'Clear',
        // Disabled reasons for state where a row has no target at all.
        noRuns: 'No command has run yet',
        outputEmpty: 'This run produced no output',
        clearNothing: 'The pane is already empty',
        // 2.12.7 「Git 控制台 → Open Log File」. Says "file" because that is the
        // distinction worth naming from this pane: everything else here is the
        // output of a git run the user just started, while the diagnostic log is
        // the app's own record — dispatch spans, slow-command warnings, and the
        // git2/gix lines that never reach a run's stderr.
        openLogFile: 'Open Log File',
        // Section headings for a both-streams clipboard copy; owned by i18n so the
        // assembly in lib/consoleOutput.ts adds no code-owned decorations.
        outHeading: '--- stdout ---',
        errHeading: '--- stderr ---',
        // Heading for one command's slice of a multi-command job's 「复制输出」
        // (lib/jobTraceCopy.ts). Names the command rather than an index because the
        // transcript a task-center row can reach may be only the newest suffix of a
        // longer job (JobTraceDto linesRetentionCapped), so a quoted number would
        // claim a position the paste cannot vouch for. The command text is engine-
        // masked before it reaches here (domain/trace.rs), never composed in the UI.
        jobSection: '--- {{command}} ---',
        // --- Job trace viewer (DESIGN.md 4.12.8 / D90) -----------------------
        // The short-list sentences are deliberately different because the engine
        // states behind them are different facts (api/types.ts JobTraceDto doc);
        // collapsing any two of them is the defect the design forbids.
        traceMenu: 'Show Command Log',
        traceTitle: 'Command Log · Job {{id}}',
        traceNote: 'Masked engine-side before it reaches this list; copies paste exactly what ran.',
        traceReload: 'Reload',
        traceFailed: 'The command log could not be loaded',
        traceUnknown: 'This job is no longer tracked',
        traceUnknownHint: 'Its record was dropped with the job, so a reload cannot bring it back.',
        traceUnavailable: 'This job left no command record',
        traceUnavailableHint: 'It either spawned no child process or tracing was not collecting for it — this does not mean it ran nothing.',
        traceEmpty: 'Nothing was recorded for this job',
        traceEmptyHint: 'Tracing was on and the job ran; no child process showed up in its record.',
        // Both numbers are engine fields (`commandsTotal` is every spawn recorded,
        // `lines` the newest suffix) — never re-derived in the UI. The plain form is
        // used only when nothing was cut, so a complete transcript never reads as a
        // partial one.
        traceCount: '{{total}} recorded command(s)',
        traceCountTruncated: '{{total}} commands in total, showing the most recent {{shown}}',
        // Which of the two caps produced the gap, in one sentence each. They stay apart
        // because the older records are unrecoverable in one case and merely unsent in
        // the other, and a support conversation turns on that difference.
        traceWhyRetention: 'Only the most recent commands of a job are kept (cap: {{bytes}}); the earlier ones are no longer in the record.',
        traceWhyMessage: 'This answer hit the single-message size cap; the older commands are still recorded but cannot cross one message.',
        // Durations render through `formatDuration` (lib/format.ts), which owns the
        // unit spelling and the locale; a key here would be a second source of truth.
        // Marks rows past the engine's 200ms warn threshold (DESIGN.md 4.12.8).
        traceSlow: ' (slow)',
        traceExit: 'exit {{code}}',
        // exitCode null is its own answer — "I stopped it", not a blank and not exit 0.
        traceStopped: 'stopped',
        traceLineMenu: 'Row actions',
        traceArgs: 'Arguments',
        // Distinct from a missing output: `git status` legitimately prints nothing.
        traceNoOutput: 'This command printed no output',
      };

export const console_zh = {
        title: 'Git 控制台',
        history: '历史',
        placeholder: '例如 git status --short',
        run: '运行',
        note: '以参数数组执行 git（不经过 shell）。破坏性命令由你自行负责。',
        empty: '请输入 git 命令',
        emptyOutput: '暂无输出。',
        loading: '加载中…',
        // 右键菜单（DESIGN.md 2.12.7）。「复制命令」复用 context.copyCommand。
        copyOutput: '复制输出',
        clear: '清空',
        noRuns: '尚未运行任何命令',
        outputEmpty: '该命令没有产生输出',
        clearNothing: '面板已经是空的',
        // 同 en-US：这里刻意说「日志文件」，因为这才是这块面板需要区分的东西——面板里全是
        // 用户刚启动的 git 运行的输出，而诊断日志是应用自己的记录：命令 span、慢命令告警、
        // 以及永远到不了某条 stderr 的 git2/gix 行。
        openLogFile: '打开日志文件',
        outHeading: '--- 标准输出 ---',
        errHeading: '--- 标准错误 ---',
        // 多命令作业「复制输出」里每条命令的分隔标题（lib/jobTraceCopy.ts）。用命令本身
        // 而不是序号命名：任务中心一行能取到的记录可能只是一个更长作业的最新后缀
        // （JobTraceDto linesRetentionCapped），写序号等于宣称一个粘贴内容无法自证的位次。
        // 命令文本在引擎侧写入时已脱敏（domain/trace.rs），UI 只做整字段转发。
        jobSection: '--- {{command}} ---',
        // --- 作业命令记录（DESIGN.md 4.12.8 / D90） ---------------------------
        // 三句"为什么列表是空的"必须各不相同：它们对应引擎三个不同的事实
        // （api/types.ts JobTraceDto 注释），合并任意两句都是设计明确禁止的缺陷。
        traceMenu: '查看命令记录',
        traceTitle: '命令记录 · 作业 {{id}}',
        traceNote: '内容在引擎侧已脱敏后才到达这里；复制的就是当时实际执行的内容。',
        traceReload: '重新加载',
        traceFailed: '无法加载命令记录',
        traceUnknown: '这条已经不记了',
        traceUnknownHint: '作业本身已被清除，记录一并丢弃，重新加载也找不回来。',
        traceUnavailable: '这条作业没有留下命令记录',
        traceUnavailableHint: '它要么没有派生子进程，要么当时未对它采集记录——这不代表它什么命令都没跑。',
        traceEmpty: '这条作业确实没有记录到命令',
        traceEmptyHint: '记录已开启且作业已运行，只是它的记录里没有出现任何子进程。',
        // 计数一律用引擎字段（commandsTotal 计全部派生次数，lines 是最新后缀），UI 不再自行推算。
        // 未被截断时只用第一句，避免完整记录读起来像残缺记录。
        traceCount: '共记录 {{total}} 条命令',
        traceCountTruncated: '共 {{total}} 条命令，只显示最近 {{shown}} 条',
        // 两处截断各自成句：旧记录在一种情况下是"引擎已经不留了"，另一种是"记着但一条消息装不下"，
        // 排障时这两句话的结论完全不同，合并就是一句没有用的话。
        traceWhyRetention: '每条作业只保留最近的命令（上限 {{bytes}}），更早的已经不在记录里了。',
        traceWhyMessage: '这次应答达到了单条消息大小上限，更早的命令仍被记录着，但无法通过一条消息送来。',
        // 时长统一走 lib/format.ts 的 formatDuration：单位拼写和地区格式由它负责，
        // 这里再放一条文案就是第二个真相来源。
        // 超过引擎 200ms warn 阈值的行（DESIGN.md 4.12.8「慢命令 >200ms 记 warn」）。
        traceSlow: '（慢）',
        traceExit: '退出码 {{code}}',
        // exitCode 为 null 是独立答案——"被我停了"，既不是空白也不是退出码 0。
        traceStopped: '已被停止',
        traceLineMenu: '行操作',
        traceArgs: '参数',
        // 与"没有输出字段"不同：`git status` 本来就可以什么都不打印。
        traceNoOutput: '该命令没有打印任何输出',
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const console_zhTW = {
  title: "Git 控制台",
  history: "歷史",
  placeholder: "例如 git status --short",
  run: "執行",
  note: "以引數陣列執行 git（不經過 shell）。破壞性命令由你自行負責。",
  empty: "請輸入 git 命令",
  emptyOutput: "暫無輸出。",
  loading: "載入中…",
  copyOutput: "複製輸出",
  clear: "清空",
  noRuns: "尚未執行任何命令",
  outputEmpty: "該命令沒有產生輸出",
  clearNothing: "面板已經是空的",
  openLogFile: "開啟日誌檔案",
  outHeading: "--- 標準輸出 ---",
  errHeading: "--- 標準錯誤 ---",
  jobSection: "--- {{command}} ---",
  traceMenu: "檢視命令記錄",
  traceTitle: "命令記錄 · 作業 {{id}}",
  traceNote: "內容在引擎側已脫敏後才到達這裡；複製的就是當時實際執行的內容。",
  traceReload: "重新載入",
  traceFailed: "無法載入命令記錄",
  traceUnknown: "這條已經不記了",
  traceUnknownHint: "作業本身已被清除，記錄一併丟棄，重新載入也找不回來。",
  traceUnavailable: "這條作業沒有留下命令記錄",
  traceUnavailableHint: "它要麼沒有派生子程序，要麼當時未對它採集記錄——這不代表它什麼命令都沒跑。",
  traceEmpty: "這條作業確實沒有記錄到命令",
  traceEmptyHint: "記錄已開啟且作業已執行，只是它的記錄裡沒有出現任何子程序。",
  traceCount: "共記錄 {{total}} 條命令",
  traceCountTruncated: "共 {{total}} 條命令，只顯示最近 {{shown}} 條",
  traceWhyRetention: "每條作業只保留最近的命令（上限 {{bytes}}），更早的已經不在記錄裡了。",
  traceWhyMessage: "這次應答達到了單條訊息大小上限，更早的命令仍被記錄著，但無法通過一條訊息送來。",
  traceSlow: "（慢）",
  traceExit: "退出碼 {{code}}",
  traceStopped: "已被停止",
  traceLineMenu: "行操作",
  traceArgs: "引數",
  traceNoOutput: "該命令沒有列印任何輸出",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const console_jaJP = {
  title: "Git コンソール",
  history: "履歴",
  placeholder: "git status --short",
  run: "実行",
  note: "git を引数配列で実行します（シェルは経由しません）。破壊的なコマンドの責任はご自身にあります。",
  empty: "git コマンドを入力してください",
  emptyOutput: "まだ出力がありません。",
  loading: "読み込んでいます…",
  copyOutput: "出力をコピー",
  clear: "クリア",
  noRuns: "まだコマンドを実行していません",
  outputEmpty: "この実行は出力なしでした",
  clearNothing: "ペインはすでに空です",
  openLogFile: "ログ ファイルを開く",
  outHeading: "--- stdout ---",
  errHeading: "--- stderr ---",
  jobSection: "--- {{command}} ---",
  traceMenu: "コマンド ログを表示",
  traceTitle: "コマンド ログ · ジョブ {{id}}",
  traceNote: "この一覧に届く前にエンジン側でマスキングしています。コピーは実際に実行されたものをそのまま貼り付けます。",
  traceReload: "再読み込み",
  traceFailed: "コマンド ログを読み込めませんでした",
  traceUnknown: "このジョブはもう追跡していません",
  traceUnknownHint: "その記録はジョブと同時に破棄されたため、再読み込みでも復元できません。",
  traceUnavailable: "このジョブはコマンド記録を残していません",
  traceUnavailableHint: "子プロセスを起動していないか、このジョブに対してトレースが収集されていません——何も実行しなかったという意味ではありません。",
  traceEmpty: "このジョブでは何も記録されていません",
  traceEmptyHint: "トレースはオンでジョブは実行されましたが、その記録に子プロセスは現れていません。",
  traceCount: "{{total}} 件のコマンドを記録しました",
  traceCountTruncated: "合計 {{total}} 件のコマンド、直近の {{shown}} 件を表示しています",
  traceWhyRetention: "ジョブの直近のコマンドのみ保持しています（上限: {{bytes}}）。それより前は記録に残っていません。",
  traceWhyMessage: "この応答は 1 メッセージのサイズ上限に達したため、古いコマンドは記録されていますが 1 つのメッセージには乗り切りません。",
  traceSlow: "（低速）",
  traceExit: "終了コード {{code}}",
  traceStopped: "停止",
  traceLineMenu: "行の操作",
  traceArgs: "引数",
  traceNoOutput: "このコマンドは出力を表示しませんでした",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const console_koKR = {
  title: "Git 콘솔",
  history: "기록",
  placeholder: "git status --short",
  run: "실행",
  note: "git을 인자 배열로 실행합니다(셸 사용 안 함). 파괴적 명령의 책임은 사용자에게 있습니다.",
  empty: "git 명령을 입력하십시오",
  emptyOutput: "아직 출력 없음.",
  loading: "불러오는 중…",
  copyOutput: "출력 복사",
  clear: "지우기",
  noRuns: "실행된 명령이 아직 없습니다",
  outputEmpty: "이 실행은 출력을 생성하지 않았습니다",
  clearNothing: "창이 이미 비어 있습니다",
  openLogFile: "로그 파일 열기",
  outHeading: "--- stdout ---",
  errHeading: "--- stderr ---",
  jobSection: "--- {{command}} ---",
  traceMenu: "명령 로그 표시",
  traceTitle: "명령 로그 · 작업 {{id}}",
  traceNote: "이 목록에 오기 전에 엔진 측에서 마스킹됩니다; 복사하면 실제로 실행된 내용이 그대로 붙여넣기됩니다.",
  traceReload: "다시 불러오기",
  traceFailed: "명령 로그를 불러올 수 없습니다",
  traceUnknown: "이 작업은 더 이상 추적되지 않습니다",
  traceUnknownHint: "기록이 작업과 함께 삭제되어 다시 불러와도 복원할 수 없습니다.",
  traceUnavailable: "이 작업은 명령 기록을 남기지 않았습니다",
  traceUnavailableHint: "자식 프로세스를 시작하지 않았거나 이 작업에 대해 추적이 수집 중이 아니었습니다 — 아무것도 실행하지 않았다는 뜻은 아닙니다.",
  traceEmpty: "이 작업에 대해 기록된 것이 없습니다",
  traceEmptyHint: "추적이 켜져 있었고 작업은 실행되었지만, 기록에 자식 프로세스가 나타나지 않았습니다.",
  traceCount: "기록된 명령 {{total}}개",
  traceCountTruncated: "총 {{total}}개 명령 중 최근 {{shown}}개 표시",
  traceWhyRetention: "작업의 최근 명령만 보관됩니다(한도: {{bytes}}); 이전 명령은 더 이상 기록에 없습니다.",
  traceWhyMessage: "이 응답이 단일 메시지 크기 한도에 도달했습니다. 이전 명령은 여전히 기록되어 있지만 한 메시지를 넘어 전달될 수 없습니다.",
  traceSlow: " (느림)",
  traceExit: "종료 코드 {{code}}",
  traceStopped: "중지됨",
  traceLineMenu: "행 작업",
  traceArgs: "인수",
  traceNoOutput: "이 명령은 출력을 출력하지 않았습니다",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const console_deDE = {
  title: "Git-Konsole",
  history: "Verlauf",
  placeholder: "git status --short",
  run: "Ausführen",
  note: "Führt git mit einem Argumentarray aus (ohne Shell). Für destruktive Befehle tragen Sie selbst die Verantwortung.",
  empty: "Geben Sie einen git-Befehl ein",
  emptyOutput: "Noch keine Ausgabe.",
  loading: "Wird geladen …",
  copyOutput: "Ausgabe kopieren",
  clear: "Leeren",
  noRuns: "Es wurde noch kein Befehl ausgeführt",
  outputEmpty: "Dieser Lauf hat keine Ausgabe erzeugt",
  clearNothing: "Das Feld ist bereits leer",
  openLogFile: "Log-Datei öffnen",
  outHeading: "--- stdout ---",
  errHeading: "--- stderr ---",
  jobSection: "--- {{command}} ---",
  traceMenu: "Befehlsprotokoll anzeigen",
  traceTitle: "Befehlsprotokoll · Auftrag {{id}}",
  traceNote: "Auf der Engine-Seite maskiert, bevor es in dieser Liste ankommt; Kopfübernahmen fügen genau das ein, was ausgeführt wurde.",
  traceReload: "Neu laden",
  traceFailed: "Das Befehlsprotokoll konnte nicht geladen werden",
  traceUnknown: "Dieser Auftrag wird nicht mehr verfolgt",
  traceUnknownHint: "Sein Datensatz wurde zusammen mit dem Auftrag verworfen, ein Neuladen kann ihn nicht zurückbringen.",
  traceUnavailable: "Dieser Auftrag hat keinen Befehlsdatensatz hinterlassen",
  traceUnavailableHint: "Entweder hat er keinen Kindprozess erzeugt, oder es wurde für ihn keine Protokollierung gesammelt – das bedeutet nicht, dass er nichts ausgeführt hat.",
  traceEmpty: "Für diesen Auftrag wurde nichts aufgezeichnet",
  traceEmptyHint: "Die Protokollierung war aktiv und der Auftrag lief; in seinem Datensatz tauchte kein Kindprozess auf.",
  traceCount: "{{total}} aufgezeichnete Befehl(e)",
  traceCountTruncated: "Insgesamt {{total}} Befehle; die neuesten {{shown}} werden angezeigt",
  traceWhyRetention: "Von einem Auftrag werden nur die neuesten Befehle behalten (Grenze: {{bytes}}); die früheren sind nicht mehr im Datensatz.",
  traceWhyMessage: "Diese Antwort hat die Größen Grenze einer einzelnen Nachricht erreicht; die älteren Befehle sind weiterhin aufgezeichnet, können aber nicht durch eine Nachricht passen.",
  traceSlow: " (langsam)",
  traceExit: "Exit {{code}}",
  traceStopped: "gestoppt",
  traceLineMenu: "Zeilenaktionen",
  traceArgs: "Argumente",
  traceNoOutput: "Dieser Befehl hat keine Ausgabe gedruckt",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const console_frFR = {
  title: "Console Git",
  history: "Historique",
  placeholder: "git status --short",
  run: "Exécuter",
  note: "Exécute git avec un tableau d'arguments (sans shell). Les commandes destructives sont sous votre responsabilité.",
  empty: "Saisissez une commande git",
  emptyOutput: "Aucune sortie pour l'instant.",
  loading: "Chargement…",
  copyOutput: "Copier la sortie",
  clear: "Effacer",
  noRuns: "Aucune commande n'a encore été exécutée",
  outputEmpty: "Cette exécution n'a produit aucune sortie",
  clearNothing: "Le volet est déjà vide",
  openLogFile: "Ouvrir le fichier journal",
  outHeading: "--- stdout ---",
  errHeading: "--- stderr ---",
  jobSection: "--- {{command}} ---",
  traceMenu: "Afficher le journal des commandes",
  traceTitle: "Journal des commandes · Tâche {{id}}",
  traceNote: "Masqué côté moteur avant d'atteindre cette liste ; les copies collent exactement ce qui s'est exécuté.",
  traceReload: "Recharger",
  traceFailed: "Le journal des commandes n'a pas pu être chargé",
  traceUnknown: "Cette tâche n'est plus suivie",
  traceUnknownHint: "Son enregistrement a été supprimé avec la tâche ; un rechargement ne peut donc pas le ramener.",
  traceUnavailable: "Cette tâche n'a laissé aucun enregistrement de commande",
  traceUnavailableHint: "Soit elle n'a lancé aucun processus enfant, soit le traçage ne collectait rien pour elle — cela ne veut pas dire qu'elle n'a rien exécuté.",
  traceEmpty: "Rien n'a été enregistré pour cette tâche",
  traceEmptyHint: "Le traçage était actif et la tâche s'est exécutée ; aucun processus enfant n'apparaît dans son enregistrement.",
  traceCount: "{{total}} commande(s) enregistrée(s)",
  traceCountTruncated: "{{total}} commandes au total, affichage des {{shown}} plus récentes",
  traceWhyRetention: "Seules les commandes les plus récentes d'une tâche sont conservées (limite : {{bytes}}) ; les plus anciennes ne sont plus dans l'enregistrement.",
  traceWhyMessage: "Cette réponse a atteint la limite de taille d'un message unique ; les commandes plus anciennes sont toujours enregistrées mais ne peuvent pas passer par un seul message.",
  traceSlow: " (lent)",
  traceExit: "code de sortie {{code}}",
  traceStopped: "arrêté",
  traceLineMenu: "Actions de la ligne",
  traceArgs: "Arguments",
  traceNoOutput: "Cette commande n'a rien affiché",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const console_esES = {
  title: "Consola de Git",
  history: "Historial",
  placeholder: "git status --short",
  run: "Ejecutar",
  note: "Ejecuta git con una matriz de argumentos (sin shell). Los comandos destructivos son responsabilidad suya.",
  empty: "Escriba un comando de git",
  emptyOutput: "Todavía no hay salida.",
  loading: "Cargando…",
  copyOutput: "Copiar salida",
  clear: "Limpiar",
  noRuns: "Todavía no se ha ejecutado ningún comando",
  outputEmpty: "Esta ejecución no produjo salida",
  clearNothing: "El panel ya está vacío",
  openLogFile: "Abrir archivo de registro",
  outHeading: "--- stdout ---",
  errHeading: "--- stderr ---",
  jobSection: "--- {{command}} ---",
  traceMenu: "Mostrar registro de comandos",
  traceTitle: "Registro de comandos · Trabajo {{id}}",
  traceNote: "Enmascarado en el motor antes de llegar a esta lista; las copias pegan exactamente lo que se ejecutó.",
  traceReload: "Volver a cargar",
  traceFailed: "No se pudo cargar el registro de comandos",
  traceUnknown: "Este trabajo ya no está registrado",
  traceUnknownHint: "Su registro se descartó junto con el trabajo, por lo que volver a cargar no puede recuperarlo.",
  traceUnavailable: "Este trabajo no dejó registro de comandos",
  traceUnavailableHint: "O no creó ningún proceso hijo o el rastreo no estaba recabando para él; eso no significa que no ejecutara nada.",
  traceEmpty: "No se registró nada para este trabajo",
  traceEmptyHint: "El rastreo estaba activo y el trabajo se ejecutó; ningún proceso hijo apareció en su registro.",
  traceCount: "{{total}} comando(s) registrado(s)",
  traceCountTruncated: "{{total}} comandos en total; se muestran los {{shown}} más recientes",
  traceWhyRetention: "Solo se conservan los comandos más recientes de un trabajo (límite: {{bytes}}); los anteriores ya no están en el registro.",
  traceWhyMessage: "Esta respuesta alcanzó el límite de tamaño de un solo mensaje; los comandos más antiguos siguen registrados pero no pueden caber en un mensaje.",
  traceSlow: " (lento)",
  traceExit: "salida {{code}}",
  traceStopped: "detenido",
  traceLineMenu: "Acciones de fila",
  traceArgs: "Argumentos",
  traceNoOutput: "Este comando no imprimió salida",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const console_ruRU = {
  title: "Консоль Git",
  history: "История",
  placeholder: "git status --short",
  run: "Выполнить",
  note: "Выполняет git с массивом аргументов (без shell). Ответственность за разрушительные команды лежит на вас.",
  empty: "Введите команду git",
  emptyOutput: "Пока нет вывода.",
  loading: "Загрузка…",
  copyOutput: "Копировать вывод",
  clear: "Очистить",
  noRuns: "Ни одна команда ещё не выполнялась",
  outputEmpty: "Этот запуск не дал вывода",
  clearNothing: "Панель уже пуста",
  openLogFile: "Открыть файл журнала",
  outHeading: "--- stdout ---",
  errHeading: "--- stderr ---",
  jobSection: "--- {{command}} ---",
  traceMenu: "Показать журнал команд",
  traceTitle: "Журнал команд · задача {{id}}",
  traceNote: "Замаскировано на стороне движка до попадания в этот список; копии вставляют ровно то, что выполнялось.",
  traceReload: "Перезагрузить",
  traceFailed: "Не удалось загрузить журнал команд",
  traceUnknown: "Эта задача больше не отслеживается",
  traceUnknownHint: "Её запись была удалена вместе с задачей, поэтому перезагрузка её не вернёт.",
  traceUnavailable: "Эта задача не оставила записи о командах",
  traceUnavailableHint: "Либо она не порождала дочерний процесс, либо трассировка для неё не вёлась — это не значит, что она ничего не выполнила.",
  traceEmpty: "Для этой задачи ничего не записано",
  traceEmptyHint: "Трассировка была включена и задача выполнилась; дочерний процесс в её записи не появился.",
  traceCount: "Записано команд: {{total}}",
  traceCountTruncated: "Всего команд: {{total}}, показаны последние {{shown}}",
  traceWhyRetention: "От задачи остаются только последние команды (лимит: {{bytes}}); более ранних в записи больше нет.",
  traceWhyMessage: "Этот ответ достиг лимита размера одного сообщения; более ранние команды всё ещё записаны, но не могут пройти в одном сообщении.",
  traceSlow: " (долго)",
  traceExit: "выход {{code}}",
  traceStopped: "остановлено",
  traceLineMenu: "Действия по строке",
  traceArgs: "Аргументы",
  traceNoOutput: "Эта команда ничего не вывела",
};
