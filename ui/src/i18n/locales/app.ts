/**
 * Copy for the `app` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const app_en = {
        name: 'git-desktop',
        welcomeTitle: 'Open a repository',
        welcomeSubtitle: 'Open a local Git repository to start reviewing changes and history.',
        openRepository: 'Open Repository',
        // The recents row already names the repository, so the row action is the
        // spec's bare 「Open」 (2.12.2) -- "Open Repository" here would restate
        // what the row says, and the dialog item keeps the longer label.
        openRecent: 'Open',
        openPath: 'Open path',
        pathPlaceholder: 'D:\\projects\\my-repo',
        recent: 'Recent repositories',
        noRecent: 'No recent repositories yet.',
        removeRecent: 'Remove from recents',
        // D209: the copy used to name the mechanism («使用 Tauri drop 事件读取真实
        // 路径»). A hint describes what the user can do, not which event delivers
        // it; and now that the open dialog's body is itself the target, the welcome
        // line states the wider truth — the whole window takes a drop.
        dropHint: 'Drop a folder anywhere in the window to open it.',
        // The drop zone's own second line (D209): the zone names the action, this
        // names the two ways in — click, or drop.
        dropHere: 'Click to choose a folder, or drag one here',
        runOutsideTauri: 'Run inside Tauri',
        runOutsideHint:
          'This UI is running in a plain browser. Git commands are unavailable until it is hosted by the Tauri shell (npm run dev inside the desktop app).',
        tauriOnlyAction: 'Available only in the desktop app',
        openFailed: 'Could not open repository',
        pathRequired: 'Enter a repository path',
        // Initialize-repository dialog (2.10.4 「不是 Git 仓库 → 初始化仓库」). One
        // label serves the dialog title, its confirm button and all three entry
        // points (Welcome, tab-strip menu, palette), because there is exactly one
        // handler behind them; the button naming the action is the confirmation.
        initRepository: 'Initialize Repository',
        initPathLabel: 'Folder',
        initHint: 'Runs git init in the chosen folder. Existing files are left untouched — they simply become untracked until you stage them.',
        initBrowse: 'Browse…',
        initPickTitle: 'Choose a folder to initialize',
        initRequired: 'Choose the folder to turn into a repository',
        initDone: 'Initialized a repository at {{path}}',
        // Welcome-page Git guidance (2.13.2-1 「检测 Git：缺失给安装引导；Windows
        // 提示 WSL 备选并显示版本」). The missing/broken bodies deliberately reuse
        // the engine's own keys (error.git_not_found / error.git_failed /
        // error.git_unparsable_version, merged from engineMessages) instead of a
        // second copy of the same diagnosis; the too-old body is screen copy
        // because the engine's generic error path renders no interpolation.
        // Versions arrive as GitProbeDto data, never as literals here.
        gitGuide: {
          titleMissing: 'Git is not available',
          titleBroken: 'Git was detected but cannot be used',
          titleTooOld: 'Git is too old',
          bodyTooOld: 'This Git is below the supported minimum ({{minimum}}); {{recommended}} or newer is recommended for this workflow. Install a newer Git or point this app to one you already have in Settings.',
          versionLine: 'Detected: Git {{version}}',
          versionUnknown: 'The Git version could not be read',
          // Same wording baseline as settings.capWslHint: a WSL git is reported,
          // never offered — the two halves must not drift apart.
          wslNote: 'A Git inside WSL (distribution {{distro}}) sees a different filesystem and agent setup, so it can only be reported — it cannot be the executable this app runs. Install Git for Windows.',
          openSettings: 'Open Git settings',
        },
      };

export const app_zh = {
        name: 'git-desktop',
        welcomeTitle: '打开仓库',
        welcomeSubtitle: '打开本地 Git 仓库，开始查看变更与历史。',
        openRepository: '打开仓库',
        // D209：原文案写了机制（「使用 Tauri drop 事件读取真实路径」）。提示条只该
        // 说用户能做什么，不该说它靠哪个事件送达；而打开对话框本身已成为目标区域，
        // 欢迎页这句也改成更真的事实——整个窗口都能接住拖放。
        dropHint: '将文件夹拖到窗口任意位置即可打开。',
        // 拖放区自己的第二行（D209）：主行说动作，这行说两条入口——点选，或拖入。
        dropHere: '点击选择文件夹，或将文件夹拖到这里',
        openRecent: '打开',
        openPath: '打开路径',
        pathPlaceholder: 'D:\\projects\\my-repo',
        recent: '最近打开的仓库',
        noRecent: '暂无最近仓库。',
        removeRecent: '从最近列表移除',
        runOutsideTauri: '请从 Tauri 中运行',
        runOutsideHint:
          '当前界面运行在普通浏览器中，Git 命令不可用。请在桌面应用内通过 Tauri 壳启动（npm run dev）。',
        tauriOnlyAction: '仅在桌面应用中可用',
        openFailed: '无法打开仓库',
        pathRequired: '请输入仓库路径',
        // 初始化仓库对话框（2.10.4「不是 Git 仓库 → 初始化仓库」）。同一个标签同时
        // 用作对话框标题、确认按钮和三个入口（欢迎页、标签条加号菜单、命令面板）的
        // 文案，因为背后只有一个处理函数；确认按钮直接说出动作，本身就是确认。
        initRepository: '初始化仓库',
        initPathLabel: '文件夹',
        initHint: '将在所选文件夹中执行 git init。现有文件不受影响——在未暂存之前仅显示为未跟踪。',
        initBrowse: '浏览…',
        initPickTitle: '选择要初始化的文件夹',
        initRequired: '请选择要转换为仓库的文件夹',
        initDone: '已在 {{path}} 初始化仓库',
        // 欢迎页 Git 引导（2.13.2-1「检测 Git：缺失给安装引导；Windows 提示 WSL
        // 备选并显示版本」）。「缺失 / 探到但异常」两种正文直接复用引擎自己的键
        // （error.git_not_found / error.git_failed / error.git_unparsable_version，
        // 由 engineMessages 合并），不再抄第二份诊断文案；「太旧」用界面文案，因为
        // 引擎的通用错误路径不做插值。版本号一律来自探测结果数据，这里不写字面量。
        gitGuide: {
          titleMissing: '未检测到 Git',
          titleBroken: '已检测到 Git，但无法使用',
          titleTooOld: 'Git 版本过低',
          bodyTooOld: '当前 Git 低于支持的下限（{{minimum}}），本工作流推荐 {{recommended}} 或更新版本。请安装更新的 Git，或在设置中指向已有的可执行文件。',
          versionLine: '检测到：Git {{version}}',
          versionUnknown: '无法读取 Git 版本号',
          // 与 settings.capWslHint 同一口径：WSL 内的 Git 只能报告，不能作为可执行
          // 文件被选择，两处的说法不许各自漂移。
          wslNote: 'WSL（发行版 {{distro}}）内的 Git 面对的是另一套文件系统与 agent 环境，只能作为信息展示，不能作为本应用调用的可执行文件。请安装 Windows 版 Git。',
          openSettings: '打开 Git 设置',
        },
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const app_zhTW = {
  name: "git-desktop",
  welcomeTitle: "開啟倉庫",
  welcomeSubtitle: "開啟本地 Git 倉庫，開始檢視變更與歷史。",
  openRepository: "開啟倉庫",
  openRecent: "開啟",
  openPath: "開啟路徑",
  pathPlaceholder: "D:\\projects\\my-repo",
  recent: "最近開啟的倉庫",
  noRecent: "暫無最近倉庫。",
  removeRecent: "從最近列表移除",
  dropHint: "將資料夾拖到視窗任意位置即可開啟。",
  dropHere: "點選選擇資料夾，或將資料夾拖到這裡",
  runOutsideTauri: "請從 Tauri 中執行",
  runOutsideHint: "當前介面執行在普通瀏覽器中，Git 命令不可用。請在桌面應用內通過 Tauri 殼啟動（npm run dev）。",
  tauriOnlyAction: "僅在桌面應用中可用",
  openFailed: "無法開啟倉庫",
  pathRequired: "請輸入倉庫路徑",
  initRepository: "初始化倉庫",
  initPathLabel: "資料夾",
  initHint: "將在所選資料夾中執行 git init。現有檔案不受影響——在未暫存之前僅顯示為未跟蹤。",
  initBrowse: "瀏覽…",
  initPickTitle: "選擇要初始化的資料夾",
  initRequired: "請選擇要轉換為倉庫的資料夾",
  initDone: "已在 {{path}} 初始化倉庫",
  gitGuide: {
    titleMissing: "未檢測到 Git",
    titleBroken: "已檢測到 Git，但無法使用",
    titleTooOld: "Git 版本過低",
    bodyTooOld: "當前 Git 低於支援的下限（{{minimum}}），本工作流推薦 {{recommended}} 或更新版本。請安裝更新的 Git，或在設定中指向已有的執行檔。",
    versionLine: "檢測到：Git {{version}}",
    versionUnknown: "無法讀取 Git 版本號",
    wslNote: "WSL（發行版 {{distro}}）內的 Git 面對的是另一套檔案系統與 agent 環境，只能作為資訊展示，不能作為本應用呼叫的執行檔。請安裝 Windows 版 Git。",
    openSettings: "開啟 Git 設定",
  },
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const app_jaJP = {
  name: "git-desktop",
  welcomeTitle: "リポジトリを開く",
  welcomeSubtitle: "ローカルの Git リポジトリを開いて、変更と履歴のレビューを始めましょう。",
  openRepository: "リポジトリを開く",
  openRecent: "開く",
  openPath: "パスを開く",
  pathPlaceholder: "D:\\projects\\my-repo",
  recent: "最近使ったリポジトリ",
  noRecent: "まだ最近使ったリポジトリはありません。",
  removeRecent: "一覧から削除",
  dropHint: "ウィンドウ内のどこにでもフォルダーをドロップして開けます。",
  dropHere: "クリックしてフォルダーを選ぶか、ここにドラッグしてください",
  runOutsideTauri: "Tauri 内で実行してください",
  runOutsideHint: "この UI は通常のブラウザーで動いています。Tauri シェルにホストされる（デスクトップ アプリ内で npm run dev を実行する）まで Git コマンドは利用できません。",
  tauriOnlyAction: "デスクトップ アプリでのみ利用できます",
  openFailed: "リポジトリを開けませんでした",
  pathRequired: "リポジトリのパスを入力してください",
  initRepository: "リポジトリを初期化",
  initPathLabel: "フォルダー",
  initHint: "選んだフォルダーで git init を実行します。既存のファイルは無傷のまま、ステージするまで未追跡になるだけです。",
  initBrowse: "参照…",
  initPickTitle: "初期化するフォルダーを選択",
  initRequired: "リポジトリにするフォルダーを選択してください",
  initDone: "{{path}} にリポジトリを初期化しました",
  gitGuide: {
    titleMissing: "Git が利用できません",
    titleBroken: "Git は検出されましたが使用できません",
    titleTooOld: "Git が古すぎます",
    bodyTooOld: "この Git はサポートする最低バージョン（{{minimum}}）を下回っています。このワークフローには {{recommended}} 以降を推奨します。より新しい Git をインストールするか、設定でお手元の新しい Git を指定してください。",
    versionLine: "検出: Git {{version}}",
    versionUnknown: "Git のバージョンを読み取れませんでした",
    wslNote: "WSL 内の Git（ディストリビューション {{distro}}）は別のファイルシステムとエージェント構成を見るため、報告するだけで、このアプリが実行する実行ファイルにはできません。Git for Windows をインストールしてください。",
    openSettings: "Git の設定を開く",
  },
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const app_koKR = {
  name: "git-desktop",
  welcomeTitle: "저장소 열기",
  welcomeSubtitle: "로컬 Git 저장소를 열어 변경과 이력 검토를 시작하십시오.",
  openRepository: "저장소 열기",
  openRecent: "열기",
  openPath: "경로 열기",
  pathPlaceholder: "D:\\projects\\my-repo",
  recent: "최근 저장소",
  noRecent: "최근 저장소가 아직 없습니다.",
  removeRecent: "최근 목록에서 제거",
  dropHint: "창의 아무 곳에나 폴더를 끌어다 놓으면 열립니다.",
  dropHere: "클릭해 폴더를 선택하거나 여기로 드래그하십시오",
  runOutsideTauri: "Tauri 안에서 실행",
  runOutsideHint: "이 UI는 일반 브라우저에서 실행 중입니다. Tauri 셸(데스크톱 앱 안에서 npm run dev)이 호스팅할 때까지 git 명령을 사용할 수 없습니다.",
  tauriOnlyAction: "데스크톱 앱에서만 사용 가능",
  openFailed: "저장소를 열 수 없습니다",
  pathRequired: "저장소 경로를 입력하십시오",
  initRepository: "저장소 초기화",
  initPathLabel: "폴더",
  initHint: "선택한 폴더에서 git init을 실행합니다. 기존 파일은 그대로 두며 — 스테이징할 때까지 추적되지 않은 상태로 됩니다.",
  initBrowse: "찾아보기…",
  initPickTitle: "초기화할 폴더 선택",
  initRequired: "저장소로 만들 폴더를 선택하십시오",
  initDone: "{{path}}에 저장소를 초기화했습니다",
  gitGuide: {
    titleMissing: "Git을 사용할 수 없습니다",
    titleBroken: "Git을 감지했지만 사용할 수 없습니다",
    titleTooOld: "Git 버전이 너무 오래되었습니다",
    bodyTooOld: "이 Git은 지원 최소 버전({{minimum}}) 미만이며, 이 워크플로에는 {{recommended}} 이상이 권장됩니다. 더 최신 Git을 설치하거나 설정에서 이미 가진 Git을 지정하십시오.",
    versionLine: "감지됨: Git {{version}}",
    versionUnknown: "Git 버전을 읽을 수 없습니다",
    wslNote: "WSL 안의 Git(디스트로 {{distro}})은 다른 파일 시스템과 에이전트 설정을 보므로 보고만 가능하고, 이 앱이 실행할 실행 파일이 될 수 없습니다. Windows용 Git을 설치하십시오.",
    openSettings: "Git 설정 열기",
  },
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const app_deDE = {
  name: "git-desktop",
  welcomeTitle: "Ein Repository öffnen",
  welcomeSubtitle: "Öffnen Sie ein lokales Git-Repository, um Änderungen und Geschichte zu prüfen.",
  openRepository: "Repository öffnen",
  openRecent: "Öffnen",
  openPath: "Pfad öffnen",
  pathPlaceholder: "D:\\projects\\my-repo",
  recent: "Zuletzt geöffnete Repositories",
  noRecent: "Noch keine zuletzt geöffneten Repositories.",
  removeRecent: "Aus der zuletzt-genutzt-Liste entfernen",
  dropHint: "Legen Sie irgendwo im Fenster einen Ordner ab, um ihn zu öffnen.",
  dropHere: "Klicken Sie, um einen Ordner zu wählen, oder ziehen Sie einen hierher",
  runOutsideTauri: "In Tauri ausführen",
  runOutsideHint: "Diese UI läuft in einem normalen Browser. Git-Befehle sind nicht verfügbar, bis sie vom Tauri-Shell gehostet wird (npm run dev in der Desktop-App).",
  tauriOnlyAction: "Nur in der Desktop-App verfügbar",
  openFailed: "Das Repository konnte nicht geöffnet werden",
  pathRequired: "Geben Sie einen Repository-Pfad ein",
  initRepository: "Repository initialisieren",
  initPathLabel: "Ordner",
  initHint: "Führt git init im gewählten Ordner aus. Vorhandene Dateien bleiben unangetastet – sie werden einfach unverfolgt, bis Sie sie stagen.",
  initBrowse: "Durchsuchen …",
  initPickTitle: "Wählen Sie einen Ordner zum Initialisieren",
  initRequired: "Wählen Sie den Ordner, der in ein Repository verwandelt werden soll",
  initDone: "Ein Repository wurde in {{path}} initialisiert",
  gitGuide: {
    titleMissing: "Git ist nicht verfügbar",
    titleBroken: "Git wurde erkannt, kann aber nicht verwendet werden",
    titleTooOld: "Git ist zu alt",
    bodyTooOld: "Dieses Git liegt unter dem unterstützten Minimum ({{minimum}}); {{recommended}} oder neuer wird für diesen Workflow empfohlen. Installieren Sie ein neueres Git oder weisen Sie diese App in den Einstellungen auf ein bereits vorhandenes hin.",
    versionLine: "Erkannt: Git {{version}}",
    versionUnknown: "Die Git-Version konnte nicht gelesen werden",
    wslNote: "Ein Git in WSL (Distribution {{distro}}) sieht ein anderes Dateisystem und eine andere Agent-Einrichtung, daher kann es nur berichtet werden – es kann nicht das von dieser App ausgeführte Programm sein. Installieren Sie Git for Windows.",
    openSettings: "Die Git-Einstellungen öffnen",
  },
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const app_frFR = {
  name: "git-desktop",
  welcomeTitle: "Ouvrir un dépôt",
  welcomeSubtitle: "Ouvrez un dépôt Git local pour commencer à passer en revue les modifications et l'historique.",
  openRepository: "Ouvrir un dépôt",
  openRecent: "Ouvrir",
  openPath: "Ouvrir un chemin",
  pathPlaceholder: "D:\\\\projects\\\\my-repo",
  recent: "Dépôts récents",
  noRecent: "Aucun dépôt récent pour l'instant.",
  removeRecent: "Retirer des récents",
  dropHint: "Déposez un dossier n'importe où dans la fenêtre pour l'ouvrir.",
  dropHere: "Cliquez pour choisir un dossier, ou glissez-en un ici",
  runOutsideTauri: "Exécutez dans Tauri",
  runOutsideHint: "Cette interface s'exécute dans un navigateur ordinaire. Les commandes Git sont indisponibles tant qu'elle n'est pas hébergée par la coque Tauri (npm run dev dans l'application de bureau).",
  tauriOnlyAction: "Disponible uniquement dans l'application de bureau",
  openFailed: "Impossible d'ouvrir le dépôt",
  pathRequired: "Saisissez un chemin de dépôt",
  initRepository: "Initialiser un dépôt",
  initPathLabel: "Dossier",
  initHint: "Exécute git init dans le dossier choisi. Les fichiers existants ne sont pas touchés — ils deviennent simplement non suivis jusqu'à ce que vous les prépariez.",
  initBrowse: "Parcourir…",
  initPickTitle: "Choisir un dossier à initialiser",
  initRequired: "Choisissez le dossier à transformer en dépôt",
  initDone: "Dépôt initialisé dans {{path}}",
  gitGuide: {
    titleMissing: "Git est indisponible",
    titleBroken: "Git a été détecté mais ne peut pas être utilisé",
    titleTooOld: "Git est trop ancien",
    bodyTooOld: "Ce Git est sous le minimum pris en charge ({{minimum}}) ; {{recommended}} ou plus récent est recommandé pour ce flux de travail. Installez un Git plus récent ou indiquez à cette application celui que vous avez déjà dans les Paramètres.",
    versionLine: "Détecté : Git {{version}}",
    versionUnknown: "La version de Git n'a pas pu être lue",
    wslNote: "Un Git dans WSL (distribution {{distro}}) voit un système de fichiers et une configuration d'agent différents ; il ne peut donc être que signalé — il ne peut pas être l'exécutable que cette application exécute. Installez Git for Windows.",
    openSettings: "Ouvrir les paramètres Git",
  },
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const app_esES = {
  name: "git-desktop",
  welcomeTitle: "Abrir un repositorio",
  welcomeSubtitle: "Abra un repositorio de Git local para empezar a revisar cambios e historial.",
  openRepository: "Abrir repositorio",
  openRecent: "Abrir",
  openPath: "Abrir ruta",
  pathPlaceholder: "D:\\projects\\my-repo",
  recent: "Repositorios recientes",
  noRecent: "Todavía no hay repositorios recientes.",
  removeRecent: "Quitar de recientes",
  dropHint: "Suelte una carpeta en cualquier parte de la ventana para abrirla.",
  dropHere: "Haga clic para elegir una carpeta, o arrastre una aquí",
  runOutsideTauri: "Ejecutar dentro de Tauri",
  runOutsideHint: "Esta interfaz se ejecuta en un navegador normal. Los comandos de Git no están disponibles hasta que los aloje el shell de Tauri (npm run dev dentro de la aplicación de escritorio).",
  tauriOnlyAction: "Disponible solo en la aplicación de escritorio",
  openFailed: "No se pudo abrir el repositorio",
  pathRequired: "Escriba una ruta de repositorio",
  initRepository: "Inicializar repositorio",
  initPathLabel: "Carpeta",
  initHint: "Ejecuta git init en la carpeta elegida. Los archivos existentes se dejan intactos — simplemente quedan sin seguimiento hasta que los lleve al área de preparación.",
  initBrowse: "Examinar…",
  initPickTitle: "Elegir una carpeta que inicializar",
  initRequired: "Elija la carpeta que convertir en repositorio",
  initDone: "Se inicializó un repositorio en {{path}}",
  gitGuide: {
    titleMissing: "Git no está disponible",
    titleBroken: "Git se detectó pero no puede usarse",
    titleTooOld: "Git es demasiado antiguo",
    bodyTooOld: "Este Git está por debajo del mínimo admitido ({{minimum}}); se recomienda {{recommended}} o más reciente para este flujo de trabajo. Instale un Git más nuevo o apunte esta aplicación a uno que ya tenga en Ajustes.",
    versionLine: "Detectado: Git {{version}}",
    versionUnknown: "La versión de Git no pudo leerse",
    wslNote: "Un Git dentro de WSL (distribución {{distro}}) ve un sistema de archivos y una configuración de agentes distintos, por lo que solo puede informarse de él — no puede ser el ejecutable que esta aplicación ejecuta. Instale Git para Windows.",
    openSettings: "Abrir los ajustes de Git",
  },
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const app_ruRU = {
  name: "git-desktop",
  welcomeTitle: "Откройте репозиторий",
  welcomeSubtitle: "Откройте локальный репозиторий Git, чтобы начать просматривать изменения и историю.",
  openRepository: "Открыть репозиторий",
  openRecent: "Открыть",
  openPath: "Открыть путь",
  pathPlaceholder: "D:\\projects\\my-repo",
  recent: "Недавние репозитории",
  noRecent: "Недавних репозиториев пока нет.",
  removeRecent: "Убрать из недавних",
  dropHint: "Перетащите папку в любое место окна, чтобы открыть её.",
  dropHere: "Щёлкните, чтобы выбрать папку, или перетащите её сюда",
  runOutsideTauri: "Запускайте внутри Tauri",
  runOutsideHint: "Этот интерфейс запущен в обычном браузере. Команды Git недоступны, пока его не размещает оболочка Tauri (npm run dev внутри настольного приложения).",
  tauriOnlyAction: "Доступно только в настольном приложении",
  openFailed: "Не удалось открыть репозиторий",
  pathRequired: "Введите путь к репозиторию",
  initRepository: "Инициализировать репозиторий",
  initPathLabel: "Папка",
  initHint: "Выполняет git init в выбранной папке. Существующие файлы остаются нетронутыми — они просто становятся неотслеживаемыми, пока вы не добавите их в индекс.",
  initBrowse: "Обзор…",
  initPickTitle: "Выберите папку для инициализации",
  initRequired: "Выберите папку, которую нужно превратить в репозиторий",
  initDone: "Репозиторий инициализирован в {{path}}",
  gitGuide: {
    titleMissing: "Git недоступен",
    titleBroken: "Git обнаружен, но не может быть использован",
    titleTooOld: "Git слишком старый",
    bodyTooOld: "Этот Git ниже поддерживаемого минимума ({{minimum}}); для этого рабочего процесса рекомендуется {{recommended}} или новее. Установите более новый Git или укажите этому приложению существующий в настройках.",
    versionLine: "Обнаружено: Git {{version}}",
    versionUnknown: "Версию Git прочитать не удалось",
    wslNote: "Git внутри WSL (дистрибутив {{distro}}) видит другую файловую систему и набор агентов, поэтому его можно только показать — он не может быть исполняемым файлом, который запускает это приложение. Установите Git for Windows.",
    openSettings: "Открыть настройки Git",
  },
};
