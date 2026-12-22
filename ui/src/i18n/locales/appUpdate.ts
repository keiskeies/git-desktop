/**
 * Copy for the `appUpdate` namespace (DESIGN.md 4.11 「更新与集成」).
 *
 * The namespace is named `appUpdate`, not `update`, on purpose: the engine already
 * owns `update.*` (`update.check.*`, `update.hold.*`, `update.delivery.*`,
 * `update.suppressed.*`, `update.busy`, `update.no_update`, `update.unavailable`)
 * and the two catalogues are deep-merged with the screen copy winning per leaf, so a
 * screen leaf under `update` would either shadow an engine sentence or be shadowed by
 * it — the same collision `locales/ignoreFile.ts` documents for `ignore.*`. Disjoint
 * namespaces make it unrepresentable.
 *
 * Keep this object non-empty even if the panel is ever reduced to one field. The i18n
 * gate (`scripts/check-i18n.mjs`) only harvests `t('a.b')` literals whose head matches
 * a namespace that has at least one leaf in a catalogue; an empty namespace silently
 * stops checking every key that uses it.
 *
 * No timeout, size or retry-count value appears in this file: every threshold the
 * panel quotes is a Rust constant described by the engine's own copy, never restated.
 */

export const appUpdate_en = {
        // The tab label. It names the subject, not the action: the panel is where you
        // decide how the app may update itself, which is true even when no update exists.
        sectionTitle: 'Updates',
        // Panel scaffolding. Labels name what the row *is*, so the tab still reads as a
        // configuration screen when the endpoint has nothing to offer.
        currentVersion: 'Running version',
        desktopOnly: 'Update management lives in the desktop app.',
        checkPolicy: 'Update checks',
        checkAutomatic: 'Automatically',
        checkManualOnly: 'Only when I ask',
        checkDisabled: 'Never',
        channel: 'Release channel',
        channelStable: 'Stable',
        channelBeta: 'Beta',
        // Button labels. Every one states the consequence it actually has: 「安装并重启」
        // says the process will end (Windows install exits — see UpdatePanel's doc note),
        // and 「跳过」 names the version so the row under 「撤销」 can stay honest.
        checkNow: 'Check now',
        downloadVersion: 'Download {{version}}',
        installNow: 'Install and restart',
        downloading: 'Downloading version {{version}}…',
        installing: 'Installing version {{version}}…',
        skipVersion: 'Skip {{version}}',
        skippedVersion: 'Skipping {{version}}',
        undoSkip: 'Undo',
        // Timestamp rows. Both render only when the engine says the moment exists
        // (`checked` / a scheduled automatic check), never from a UI-side guess; the
        // value itself is an `Intl` rendering, so the leaf is the label, not the date.
        lastChecked: 'Last checked: {{time}}',
        autoCheckLabel: 'Next automatic check:',
        // The honesty line required by the Windows install path: the process always
        // exits, so 「不强制」 means "you choose when, never mid-operation".
        windowsExitNote:
                'Installing always restarts the app: the installer takes over and this window closes. Nothing installs by itself — this button is your choice of when, so press it once your current work is at a stopping point.',
        // Notice (in-window, dismissible). Two states because the action differs: an
        // announcement can be downloaded or skipped; a verified download can only be
        // installed, and that action survives dismissal.
        noticeTitle: 'Update available',
        noticeBody: 'Version {{version}} is available for this app.',
        downloadedTitle: 'Update ready to install',
        downloadedBody: 'Version {{version}} is downloaded and verified. Installing restarts the app.',
        closeNotice: 'Dismiss',
        // The confirm step before install — a press that ends the process must not be a
        // stray click's consequence.
        confirmInstall: 'Install version {{version}} now? The app exits and reopens when the installer is done.',
};

export const appUpdate_zh = {
        sectionTitle: '更新',
        currentVersion: '当前版本',
        desktopOnly: '更新管理仅在桌面应用内可用。',
        checkPolicy: '更新检查',
        checkAutomatic: '自动检查',
        checkManualOnly: '仅在我要求时',
        checkDisabled: '从不检查',
        channel: '更新通道',
        channelStable: '稳定版',
        channelBeta: '测试版',
        checkNow: '检查更新',
        downloadVersion: '下载 {{version}}',
        installNow: '安装并重启',
        downloading: '正在下载 {{version}}…',
        installing: '正在安装 {{version}}…',
        skipVersion: '跳过 {{version}}',
        skippedVersion: '已跳过 {{version}}',
        undoSkip: '撤销',
        lastChecked: '上次检查：{{time}}',
        autoCheckLabel: '下次自动检查：',
        windowsExitNote:
                '安装一定会重启应用：安装程序接管后此窗口会关闭。更新绝不会自行安装——何时安装由这个按钮由你决定，请在手头工作告一段落后再点击。',
        noticeTitle: '有新版本可用',
        noticeBody: '版本 {{version}} 已可下载。',
        downloadedTitle: '更新已下载完成',
        downloadedBody: '版本 {{version}} 已下载并通过校验。安装将重启应用。',
        closeNotice: '忽略',
        confirmInstall: '现在安装 {{version}}？应用将退出，安装完成后重新打开。',
};

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const appUpdate_zhTW = {
  sectionTitle: "更新",
  currentVersion: "當前版本",
  desktopOnly: "更新管理僅在桌面應用內可用。",
  checkPolicy: "更新檢查",
  checkAutomatic: "自動檢查",
  checkManualOnly: "僅在我要求時",
  checkDisabled: "從不檢查",
  channel: "更新通道",
  channelStable: "穩定版",
  channelBeta: "測試版",
  checkNow: "檢查更新",
  downloadVersion: "下載 {{version}}",
  installNow: "安裝並重啟",
  downloading: "正在下載 {{version}}…",
  installing: "正在安裝 {{version}}…",
  skipVersion: "跳過 {{version}}",
  skippedVersion: "已跳過 {{version}}",
  undoSkip: "復原",
  lastChecked: "上次檢查：{{time}}",
  autoCheckLabel: "下次自動檢查：",
  windowsExitNote: "安裝一定會重啟應用：安裝程式接管後此視窗會關閉。更新絕不會自行安裝——何時安裝由這個按鈕由你決定，請在手頭工作告一段落後再點選。",
  noticeTitle: "有新版本可用",
  noticeBody: "版本 {{version}} 已可下載。",
  downloadedTitle: "更新已下載完成",
  downloadedBody: "版本 {{version}} 已下載並通過校驗。安裝將重啟應用。",
  closeNotice: "忽略",
  confirmInstall: "現在安裝 {{version}}？應用將退出，安裝完成後重新開啟。",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const appUpdate_jaJP = {
  sectionTitle: "更新",
  currentVersion: "実行中のバージョン",
  desktopOnly: "更新管理はデスクトップ アプリにあります。",
  checkPolicy: "更新の確認",
  checkAutomatic: "自動で",
  checkManualOnly: "依頼したときだけ",
  checkDisabled: "行わない",
  channel: "リリース チャネル",
  channelStable: "安定版",
  channelBeta: "ベータ版",
  checkNow: "今すぐ確認",
  downloadVersion: "バージョン {{version}} をダウンロード",
  installNow: "インストールして再起動",
  downloading: "バージョン {{version}} をダウンロードしています…",
  installing: "バージョン {{version}} をインストールしています…",
  skipVersion: "バージョン {{version}} をスキップ",
  skippedVersion: "バージョン {{version}} をスキップ中です",
  undoSkip: "元に戻す",
  lastChecked: "最終確認: {{time}}",
  autoCheckLabel: "次の自動確認:",
  windowsExitNote: "インストールするとアプリは必ず再起動します: インストーラーが引き継ぎ、このウィンドウは閉じます。何も勝手にインストールされません——このボタンはいつ実施するかのあなたの選択なので、今の作業が区切りのよいところで押してください。",
  noticeTitle: "更新が利用できます",
  noticeBody: "このアプリにバージョン {{version}} が利用できます。",
  downloadedTitle: "インストール-ready な更新",
  downloadedBody: "バージョン {{version}} はダウンロードと検証が済んでいます。インストールするとアプリが再起動します。",
  closeNotice: "閉じる",
  confirmInstall: "バージョン {{version}} を今すぐインストールしますか？ インストーラー完了後にアプリは終了し、開き直ります。",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const appUpdate_koKR = {
  sectionTitle: "업데이트",
  currentVersion: "실행 중인 버전",
  desktopOnly: "업데이트 관리는 데스크톱 앱에서 제공합니다.",
  checkPolicy: "업데이트 확인",
  checkAutomatic: "자동으로",
  checkManualOnly: "요청할 때만",
  checkDisabled: "전체 사용 안 함",
  channel: "릴리스 채널",
  channelStable: "안정",
  channelBeta: "베타",
  checkNow: "지금 확인",
  downloadVersion: "{{version}} 다운로드",
  installNow: "설치 후 다시 시작",
  downloading: "버전 {{version}} 다운로드 중…",
  installing: "버전 {{version}} 설치 중…",
  skipVersion: "{{version}} 건너뛰기",
  skippedVersion: "{{version}}을(를) 건너뛰는 중",
  undoSkip: "실행 취소",
  lastChecked: "마지막 확인: {{time}}",
  autoCheckLabel: "다음 자동 확인:",
  windowsExitNote: "설치하면 항상 앱을 다시 시작합니다: 설치 프로그램이 이어받고 이 창이 닫힙니다. 저절로 설치되는 것은 없습니다 — 이 버튼은 언제 설치할지 직접 고르는 것이므로, 현재 작업이 끊기는 시점에 누르십시오.",
  noticeTitle: "업데이트 사용 가능",
  noticeBody: "이 앱에 버전 {{version}}을(를) 사용할 수 있습니다.",
  downloadedTitle: "설치 준비된 업데이트",
  downloadedBody: "버전 {{version}}을(를) 다운로드하고 검증했습니다. 설치하면 앱이 다시 시작됩니다.",
  closeNotice: "닫기",
  confirmInstall: "지금 버전 {{version}}을(를) 설치할까요? 설치 프로그램이 끝나면 앱이 종료되고 다시 열립니다.",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const appUpdate_deDE = {
  sectionTitle: "Updates",
  currentVersion: "Laufende Version",
  desktopOnly: "Die Update-Verwaltung sitzt in der Desktop-App.",
  checkPolicy: "Update-Prüfungen",
  checkAutomatic: "Automatisch",
  checkManualOnly: "Nur wenn ich frage",
  checkDisabled: "Nie",
  channel: "Release-Kanal",
  channelStable: "Stable",
  channelBeta: "Beta",
  checkNow: "Jetzt prüfen",
  downloadVersion: "{{version}} herunterladen",
  installNow: "Installieren und neu starten",
  downloading: "Version {{version}} wird heruntergeladen …",
  installing: "Version {{version}} wird installiert …",
  skipVersion: "{{version}} überspringen",
  skippedVersion: "{{version}} wird übersprungen",
  undoSkip: "Rückgängig",
  lastChecked: "Letzte Prüfung: {{time}}",
  autoCheckLabel: "Nächste automatische Prüfung:",
  windowsExitNote: "Die Installation startet die App immer neu: Der Installationsprogramm übernimmt, und dieses Fenster schließt sich. Nichts installiert sich von selbst – diese Schaltfläche ist Ihre Wahl des Zeitpunkts, drücken Sie sie also, sobald Ihre aktuelle Arbeit an einem Haltepunkt ist.",
  noticeTitle: "Update verfügbar",
  noticeBody: "Für diese App ist Version {{version}} verfügbar.",
  downloadedTitle: "Update bereit zur Installation",
  downloadedBody: "Version {{version}} ist geladen und verifiziert. Die Installation startet die App neu.",
  closeNotice: "Verwerfen",
  confirmInstall: "Version {{version}} jetzt installieren? Die App beendet sich und öffnet sich neu, wenn das Installationsprogramm fertig ist.",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const appUpdate_frFR = {
  sectionTitle: "Mises à jour",
  currentVersion: "Version en cours",
  desktopOnly: "La gestion des mises à jour se trouve dans l'application de bureau.",
  checkPolicy: "Vérifications de mise à jour",
  checkAutomatic: "Automatiquement",
  checkManualOnly: "Seulement quand je le demande",
  checkDisabled: "Jamais",
  channel: "Canal de publication",
  channelStable: "Stable",
  channelBeta: "Bêta",
  checkNow: "Vérifier maintenant",
  downloadVersion: "Télécharger la version {{version}}",
  installNow: "Installer et redémarrer",
  downloading: "Téléchargement de la version {{version}}…",
  installing: "Installation de la version {{version}}…",
  skipVersion: "Sauter {{version}}",
  skippedVersion: "{{version}} est sautée",
  undoSkip: "Annuler",
  lastChecked: "Dernière vérification : {{time}}",
  autoCheckLabel: "Prochaine vérification automatique :",
  windowsExitNote: "L'installation redémarre toujours l'application : l'installateur prend la main et cette fenêtre se ferme. Rien ne s'installe tout seul — ce bouton est votre choix du moment ; appuyez dessus quand votre travail en cours est à un point d'arrêt.",
  noticeTitle: "Mise à jour disponible",
  noticeBody: "La version {{version}} est disponible pour cette application.",
  downloadedTitle: "Mise à jour prête à installer",
  downloadedBody: "La version {{version}} est téléchargée et vérifiée. L'installation redémarre l'application.",
  closeNotice: "Ignorer",
  confirmInstall: "Installer la version {{version}} maintenant ? L'application se fermera et se rouvrira quand l'installateur aura fini.",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const appUpdate_esES = {
  sectionTitle: "Actualizaciones",
  currentVersion: "Versión en ejecución",
  desktopOnly: "La gestión de actualizaciones vive en la aplicación de escritorio.",
  checkPolicy: "Comprobaciones de actualizaciones",
  checkAutomatic: "Automáticamente",
  checkManualOnly: "Solo cuando yo lo pida",
  checkDisabled: "Nunca",
  channel: "Canal de versiones",
  channelStable: "Estable",
  channelBeta: "Beta",
  checkNow: "Comprobar ahora",
  downloadVersion: "Descargar {{version}}",
  installNow: "Instalar y reiniciar",
  downloading: "Descargando la versión {{version}}…",
  installing: "Instalando la versión {{version}}…",
  skipVersion: "Omitir {{version}}",
  skippedVersion: "Se omite {{version}}",
  undoSkip: "Deshacer",
  lastChecked: "Última comprobación: {{time}}",
  autoCheckLabel: "Próxima comprobación automática:",
  windowsExitNote: "Instalar siempre reinicia la aplicación: el instalador toma el control y esta ventana se cierra. Nada se instala solo; este botón es su decisión de cuándo, así que púlselo cuando su trabajo actual esté en un punto de pausa.",
  noticeTitle: "Actualización disponible",
  noticeBody: "La versión {{version}} está disponible para esta aplicación.",
  downloadedTitle: "Actualización lista para instalar",
  downloadedBody: "La versión {{version}} se ha descargado y verificado. Instalarla reinicia la aplicación.",
  closeNotice: "Descartar",
  confirmInstall: "¿Instalar ahora la versión {{version}}? La aplicación se cierra y se reabre cuando el instalador termine.",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const appUpdate_ruRU = {
  sectionTitle: "Обновления",
  currentVersion: "Текущая версия",
  desktopOnly: "Управление обновлениями доступно в настольном приложении.",
  checkPolicy: "Проверка обновлений",
  checkAutomatic: "Автоматически",
  checkManualOnly: "Только когда я прошу",
  checkDisabled: "Никогда",
  channel: "Канал выпусков",
  channelStable: "Стабильный",
  channelBeta: "Бета",
  checkNow: "Проверить сейчас",
  downloadVersion: "Скачать {{version}}",
  installNow: "Установить и перезапустить",
  downloading: "Скачивание версии {{version}}…",
  installing: "Установка версии {{version}}…",
  skipVersion: "Пропустить {{version}}",
  skippedVersion: "Пропущена {{version}}",
  undoSkip: "Отменить",
  lastChecked: "Последняя проверка: {{time}}",
  autoCheckLabel: "Следующая автоматическая проверка:",
  windowsExitNote: "Установка всегда перезапускает приложение: установку подхватит установщик, и это окно закроется. Ничего не устанавливается само — эта кнопка выбирает момент, поэтому нажмите её, когда текущая работа будет на удобной точке остановки.",
  noticeTitle: "Доступно обновление",
  noticeBody: "Для этого приложения доступна версия {{version}}.",
  downloadedTitle: "Обновление готово к установке",
  downloadedBody: "Версия {{version}} скачана и проверена. Установка перезапустит приложение.",
  closeNotice: "Скрыть",
  confirmInstall: "Установить версию {{version}} сейчас? Приложение закроется и откроется снова по завершении установки.",
};
