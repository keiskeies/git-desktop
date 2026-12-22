/**
 * Copy for the `remotes` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const remotes_en = {
        title: 'Manage Remotes',
        empty: 'No remotes configured yet.',
        add: 'Add',
        addTitle: 'Add remote',
        addHint: 'Name is used as a ref prefix: refs/remotes/<name>/…',
        // Example remote name, not translatable copy: `origin` is git's conventional
        // default name, so the value stays literally "origin" in both locales and
        // the explanation lives here in the key (addHint carries the used advice).
        nameExample: 'origin',
        urlPlaceholder: 'https://host/owner/repo.git',
        added: 'Added remote {{name}}',
        // 「添加时可选 Fetch remote」 (DESIGN.md 2.11.1, D52④). The row shows before
        // the add and defaults OFF: adding a remote is a config write, fetching
        // is a network round trip, and the checkbox is where the user learns
        // which of the two this click will do.
        fetchAfterAdd: 'Fetch this remote right away',
        fetchAfterAddDesc: 'Contacts the new remote over the network and downloads its branches; off by default',
        fetching: 'Fetching {{name}}…',
        // D52④'s split announcement: the config write survived, so the fetch
        // notice says so — a fetch refusal must never read as 「add failed」.
        addedFetchFailed: 'Remote {{name}} was added; only the fetch did not succeed',
        renamed: 'Renamed remote to {{name}}',
        removed: 'Removed remote {{name}}',
        rename: 'Rename remote',
        remove: 'Remove remote',
        removeTitle: 'Remove remote {{name}}?',
        // Measured on git 2.56.0.windows.2 (`.tmp/r86c-copy/rmtree-probe2/`):
        // `git remote remove` deletes the remote's own config, its
        // refs/remotes/<name>/*, AND every branch.<b>.remote/branch.<b>.merge
        // pointing at it — `feat@{upstream}` then prints 「no upstream
        // configured」 (rc 128). The old body disclosed only the tracking refs
        // and hid the config sweep, the part the user notices afterwards.
        // Built by lib/remoteOps (shared with BranchPane so the two dialogs
        // cannot drift); no branch count — neither surface holds the tracking
        // config to derive one from.
        removeBody:
          'The remote — its URL and fetch configuration — its remote-tracking branches, and the upstream tracking configuration of every local branch that tracked it are all deleted.',
        // The reassurance half, and it is measured too: local branch tips were
        // identical before and after, and a branch tracking a DIFFERENT remote
        // kept both its config entries and its resolved upstream
        // (`other@{upstream}` → `backup/other`, rc 0). 「Nothing is sent to the
        // server」 is the engine's own GIT_TRACE measurement (cli.rs
        // `remove_remote`: no transport, no external program).
        removeSurvives:
          'Local branches and their commits are untouched, branches that track a different remote keep their upstream, and nothing is sent to the server.',
        save: 'Save',
        urlRequired: 'Enter a remote URL',
        copyUrl: 'Copy URL',
        copyUrlMasked: 'Any credential in the URL is removed',
        editUrl: 'Change URL',
        urlSaved: 'Updated the URL of {{name}}',
        credentialsWarning:
          'This URL embeds a credential, so it is shown without the login or password. Store the credential in your credential helper instead.',
        manageFor: 'Manage remote {{name}}',
      };

export const remotes_zh = {
        title: '管理远程仓库',
        empty: '尚未配置远程仓库。',
        add: '添加',
        addTitle: '添加远程',
        addHint: '名称会作为引用前缀：refs/remotes/<名称>/…',
        // 同 en-US：origin 是 git 约定的默认远程名，两种语言取值一致、不翻译；
        // 说明由 addHint 承担。
        nameExample: 'origin',
        urlPlaceholder: 'https://host/owner/repo.git',
        added: '已添加远程 {{name}}',
        fetchAfterAdd: '添加后立即获取这个远程',
        fetchAfterAddDesc: '会立即通过网络联系新远程并下载其分支；默认不勾选',
        fetching: '正在获取 {{name}}…',
        addedFetchFailed: '远程 {{name}} 已添加，仅 Fetch 未成功',
        renamed: '远程已重命名为 {{name}}',
        removed: '已移除远程 {{name}}',
        rename: '重命名远程',
        remove: '移除远程',
        removeTitle: '移除远程 {{name}}？',
        // 与 en 同源同断言（`.tmp/r86c-copy/rmtree-probe2/` 实测）：删除远程
        // 自身的配置与远程跟踪分支之外，还会删掉所有指向它的
        // branch.<分支>.remote / branch.<分支>.merge——之后 `feat@{upstream}`
        // 报「no upstream configured」（rc 128）。旧文案只说跟踪分支，漏掉
        // 用户事后最先察觉的上游绑定。弹窗由 lib/remoteOps 统一生成，
        // 不写分支数——界面上没有可推算该数字的数据。
        removeBody:
          '远程本身（地址与抓取配置）、它的远程跟踪分支，以及所有以它为上游的本地分支的上游跟踪配置，都会被删除。',
        // 放心话同样经过实测：本地分支尖端前后一致；跟踪其他远程的分支
        // 配置与上游解析都不受影响（`other@{upstream}` → `backup/other`，rc 0）。
        // 「不会向服务器发送任何内容」是引擎 GIT_TRACE 实测结论（cli.rs
        // `remove_remote`：无传输、无外部程序）。
        removeSurvives:
          '本地分支及其提交不受影响，跟踪其他远程的分支仍保留各自的上游，且不会向服务器发送任何内容。',
        save: '保存',
        urlRequired: '请输入远程地址',
        copyUrl: '复制地址',
        copyUrlMasked: '已移除地址中的凭据',
        editUrl: '修改地址',
        urlSaved: '已更新 {{name}} 的地址',
        credentialsWarning: '该地址内嵌了凭据，因此显示时已去掉登录名与密码。请改用凭据助手保存凭据。',
        manageFor: '管理远程 {{name}}',
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const remotes_zhTW = {
  title: "管理遠端倉庫",
  empty: "尚未配置遠端倉庫。",
  add: "新增",
  addTitle: "新增遠端",
  addHint: "名稱會作為引用字首：refs/remotes/<名稱>/…",
  nameExample: "origin",
  urlPlaceholder: "https://host/owner/repo.git",
  added: "已新增遠端 {{name}}",
  fetchAfterAdd: "新增後立即獲取這個遠端",
  fetchAfterAddDesc: "會立即通過網路聯絡新遠端並下載其分支；預設不勾選",
  fetching: "正在獲取 {{name}}…",
  addedFetchFailed: "遠端 {{name}} 已新增，僅 Fetch 未成功",
  renamed: "遠端已重新命名為 {{name}}",
  removed: "已移除遠端 {{name}}",
  rename: "重新命名遠端",
  remove: "移除遠端",
  removeTitle: "移除遠端 {{name}}？",
  removeBody: "遠端本身（地址與抓取配置）、它的遠端跟蹤分支，以及所有以它為上游的本地分支的上游跟蹤配置，都會被刪除。",
  removeSurvives: "本地分支及其提交不受影響，跟蹤其他遠端的分支仍保留各自的上游，且不會向伺服器傳送任何內容。",
  save: "儲存",
  urlRequired: "請輸入遠端地址",
  copyUrl: "複製地址",
  copyUrlMasked: "已移除地址中的憑據",
  editUrl: "修改地址",
  urlSaved: "已更新 {{name}} 的地址",
  credentialsWarning: "該地址內嵌了憑據，因此顯示時已去掉登入名與密碼。請改用憑據助手儲存憑據。",
  manageFor: "管理遠端 {{name}}",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const remotes_jaJP = {
  title: "リモートを管理",
  empty: "まだリモートが設定されていません。",
  add: "追加",
  addTitle: "リモートを追加",
  addHint: "名前は ref の接頭辞として使われます: refs/remotes/<name>/…",
  nameExample: "origin",
  urlPlaceholder: "https://host/owner/repo.git",
  added: "リモート {{name}} を追加しました",
  fetchAfterAdd: "このリモートをすぐにフェッチ",
  fetchAfterAddDesc: "新しいリモートにネットワークで接続してブランチをダウンロードします。既定ではオフです",
  fetching: "{{name}} をフェッチしています…",
  addedFetchFailed: "リモート {{name}} は追加しましたが、フェッチだけ成功しませんでした",
  renamed: "リモートを {{name}} に名前変更しました",
  removed: "リモート {{name}} を削除しました",
  rename: "リモートを名前変更",
  remove: "リモートを削除",
  removeTitle: "リモート {{name}} を削除しますか？",
  removeBody: "リモート——その URL とフェッチ設定——、そのリモート追跡ブランチ、そしてそれを追跡していたすべてのローカルブランチの上流追跡設定が、すべて削除されます。",
  removeSurvives: "ローカルブランチとそのコミットは無傷で、別のリモートを追跡するブランチは上流を保ち、サーバーには何も送信されません。",
  save: "保存",
  urlRequired: "リモート URL を入力してください",
  copyUrl: "URL をコピー",
  copyUrlMasked: "URL 内の資格情報は削除されます",
  editUrl: "URL を変更",
  urlSaved: "{{name}} の URL を更新しました",
  credentialsWarning: "この URL には資格情報が埋め込まれているため、ログイン名とパスワードを伏せて表示しています。資格情報は資格情報ヘルパーに保存してください。",
  manageFor: "リモート {{name}} を管理",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const remotes_koKR = {
  title: "원격 관리",
  empty: "아직 구성된 원격이 없습니다.",
  add: "추가",
  addTitle: "원격 추가",
  addHint: "이름은 ref 접두사로 쓰입니다: refs/remotes/<name>/…",
  nameExample: "origin",
  urlPlaceholder: "https://host/owner/repo.git",
  added: "원격 {{name}}을(를) 추가했습니다",
  fetchAfterAdd: "이 원격을 즉시 페치",
  fetchAfterAddDesc: "새 원격에 네트워크로 연결해 브랜치를 다운로드합니다. 기본값은 끔",
  fetching: "{{name}} 페치 중…",
  addedFetchFailed: "원격 {{name}}은(는) 추가되었으며, 페치만 성공하지 못했습니다",
  renamed: "원격 이름을 {{name}}(으)로 변경했습니다",
  removed: "원격 {{name}}을(를) 제거했습니다",
  rename: "원격 이름 바꾸기",
  remove: "원격 제거",
  removeTitle: "원격 {{name}}을(를) 제거할까요?",
  removeBody: "원격 — URL과 페치 구성 — 및 원격 추적 브랜치, 그리고 이를 추적하던 모든 로컬 브랜치의 업스트림 추적 구성이 모두 삭제됩니다.",
  removeSurvives: "로컬 브랜치와 그 커밋은 그대로이며, 다른 원격을 추적하는 브랜치는 업스트림을 유지하고, 서버로 보내는 것은 없습니다.",
  save: "저장",
  urlRequired: "원격 URL을 입력하십시오",
  copyUrl: "URL 복사",
  copyUrlMasked: "URL의 자격 증명은 제거됩니다",
  editUrl: "URL 변경",
  urlSaved: "{{name}}의 URL을 업데이트했습니다",
  credentialsWarning: "이 URL에 자격 증명이 포함되어 있어 로그인이나 암호 없이 표시됩니다. 대신 자격 증명 도우미에 자격 증명을 저장하십시오.",
  manageFor: "원격 {{name}} 관리",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const remotes_deDE = {
  title: "Remotes verwalten",
  empty: "Noch keine Remotes konfiguriert.",
  add: "Hinzufügen",
  addTitle: "Remote hinzufügen",
  addHint: "Der Name wird als Ref-Präfix verwendet: refs/remotes/<name>/…",
  nameExample: "origin",
  urlPlaceholder: "https://host/owner/repo.git",
  added: "Remote {{name}} hinzugefügt",
  fetchAfterAdd: "Dieses Remote sofort fetchen",
  fetchAfterAddDesc: "Kontaktiert das neue Remote über das Netzwerk und lädt seine Branches herunter; standardmäßig aus",
  fetching: "{{name}} wird geholt …",
  addedFetchFailed: "Remote {{name}} wurde hinzugefügt; nur das Fetchen war nicht erfolgreich",
  renamed: "Remote in {{name}} umbenannt",
  removed: "Remote {{name}} entfernt",
  rename: "Remote umbenennen",
  remove: "Remote entfernen",
  removeTitle: "Remote {{name}} entfernen?",
  removeBody: "Das Remote – seine URL und Fetch-Konfiguration –, seine Remote-Tracking-Branches und die Upstream-Tracking-Konfiguration jedes lokalen Branches, der es verfolgte, werden alle gelöscht.",
  removeSurvives: "Lokale Branches und ihre Commits bleiben unangetastet, Branches, die ein anderes Remote verfolgen, behalten ihr Upstream, und an den Server wird nichts gesendet.",
  save: "Speichern",
  urlRequired: "Geben Sie eine Remote-URL ein",
  copyUrl: "URL kopieren",
  copyUrlMasked: "Ein Anmeldedatensatz in der URL wird entfernt",
  editUrl: "URL ändern",
  urlSaved: "Die URL von {{name}} wurde aktualisiert",
  credentialsWarning: "Diese URL bettet einen Anmeldedatensatz ein, daher wird sie ohne Login oder Passwort gezeigt. Speichern Sie den Anmeldedatensatz stattdessen in Ihrem Credential Helper.",
  manageFor: "Remote {{name}} verwalten",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const remotes_frFR = {
  title: "Gérer les remotes",
  empty: "Aucun remote configuré pour l'instant.",
  add: "Ajouter",
  addTitle: "Ajouter un remote",
  addHint: "Le nom sert de préfixe de ref : refs/remotes/<name>/…",
  nameExample: "origin",
  urlPlaceholder: "https://host/owner/repo.git",
  added: "Remote {{name}} ajouté",
  fetchAfterAdd: "Récupérer ce remote immédiatement",
  fetchAfterAddDesc: "Contacte le nouveau remote par le réseau et télécharge ses branches ; désactivé par défaut",
  fetching: "Récupération de {{name}}…",
  addedFetchFailed: "Le remote {{name}} a été ajouté ; seule la récupération n'a pas réussi",
  renamed: "Remote renommé en {{name}}",
  removed: "Remote {{name}} retiré",
  rename: "Renommer le remote",
  remove: "Retirer le remote",
  removeTitle: "Retirer le remote {{name}} ?",
  removeBody: "Le remote — son URL et sa configuration de récupération — ses branches remote-tracking, et la configuration de suivi upstream de chaque branche locale qui le suivait, tout est supprimé.",
  removeSurvives: "Les branches locales et leurs commits sont intacts ; les branches qui suivent un autre remote gardent leur upstream, et rien n'est envoyé au serveur.",
  save: "Enregistrer",
  urlRequired: "Saisissez une URL de remote",
  copyUrl: "Copier l'URL",
  copyUrlMasked: "Tout identifiant dans l'URL est retiré",
  editUrl: "Changer l'URL",
  urlSaved: "URL de {{name}} mise à jour",
  credentialsWarning: "Cette URL intègre un identifiant ; elle est donc affichée sans le login ni le mot de passe. Stockez plutôt l'identifiant dans votre gestionnaire d'identifiants.",
  manageFor: "Gérer le remote {{name}}",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const remotes_esES = {
  title: "Gestionar remotos",
  empty: "Todavía no hay remotos configurados.",
  add: "Añadir",
  addTitle: "Añadir remoto",
  addHint: "El nombre se usa como prefijo de referencia: refs/remotes/<name>/…",
  nameExample: "origin",
  urlPlaceholder: "https://host/owner/repo.git",
  added: "Añadido el remoto {{name}}",
  fetchAfterAdd: "Extraer este remoto inmediatamente",
  fetchAfterAddDesc: "Contacta con el remoto nuevo por la red y descarga sus ramas; desactivado de forma predeterminada",
  fetching: "Extrayendo {{name}}…",
  addedFetchFailed: "El remoto {{name}} se añadió; solo la extracción no tuvo éxito",
  renamed: "Remoto renombrado a {{name}}",
  removed: "Quitado el remoto {{name}}",
  rename: "Renombrar remoto",
  remove: "Quitar remoto",
  removeTitle: "¿Quitar el remoto {{name}}?",
  removeBody: "El remoto —su URL y su configuración de extracción—, sus ramas de seguimiento remoto y la configuración de seguimiento upstream de cada rama local que lo seguía se eliminan todos.",
  removeSurvives: "Las ramas locales y sus commits quedan intactos, las ramas que siguen un remoto distinto conservan su upstream, y no se envía nada al servidor.",
  save: "Guardar",
  urlRequired: "Escriba una URL de remoto",
  copyUrl: "Copiar URL",
  copyUrlMasked: "Cualquier credencial de la URL se elimina",
  editUrl: "Cambiar URL",
  urlSaved: "Actualizada la URL de {{name}}",
  credentialsWarning: "Esta URL incrusta una credencial, por lo que se muestra sin el usuario ni la contraseña. Guarde la credencial en su asistente de credenciales en su lugar.",
  manageFor: "Gestionar el remoto {{name}}",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const remotes_ruRU = {
  title: "Управление удалёнными репозиториями",
  empty: "Удалённые репозитории ещё не настроены.",
  add: "Добавить",
  addTitle: "Добавить удалённый репозиторий",
  addHint: "Имя используется как префикс ссылок: refs/remotes/<name>/…",
  nameExample: "origin",
  urlPlaceholder: "https://host/owner/repo.git",
  added: "Добавлен удалённый репозиторий {{name}}",
  fetchAfterAdd: "Получить этот удалённый репозиторий сразу",
  fetchAfterAddDesc: "Свяжется с новым удалённым репозиторием по сети и загрузит его ветки; по умолчанию выключено",
  fetching: "Получение {{name}}…",
  addedFetchFailed: "Удалённый репозиторий {{name}} добавлен; только получение не удалось",
  renamed: "Удалённый репозиторий переименован в {{name}}",
  removed: "Удалённый репозиторий {{name}} удалён",
  rename: "Переименовать удалённый репозиторий",
  remove: "Удалить удалённый репозиторий",
  removeTitle: "Удалить удалённый репозиторий {{name}}?",
  removeBody: "Удаляется всё о удалённом репозитории — его URL и конфигурация получения, его отслеживающие удалённые ветки и настройки отслеживания вышестоящей ветки у каждой локальной ветки, что отслеживала его.",
  removeSurvives: "Локальные ветки и их коммиты не затронуты, ветки, отслеживающие другой удалённый репозиторий, сохраняют свою вышестоящую ветку, и на сервер ничего не отправляется.",
  save: "Сохранить",
  urlRequired: "Введите URL удалённого репозитория",
  copyUrl: "Копировать URL",
  copyUrlMasked: "Учётные данные из URL удалены",
  editUrl: "Изменить URL",
  urlSaved: "URL {{name}} обновлён",
  credentialsWarning: "Этот URL встраивает учётные данные, поэтому показан без логина или пароля. Храните учётные данные в помощнике по учётным данным.",
  manageFor: "Управление удалённым репозиторием {{name}}",
};
