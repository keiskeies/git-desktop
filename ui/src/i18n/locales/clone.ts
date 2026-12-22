/**
 * Copy for the `clone` namespace (DESIGN.md 4.9), en-US then zh-CN. One module
 * per namespace: a feature change edits only the copy it owns, and
 * ../resources.ts fixes the locale shape for the whole catalog.
 */

export const clone_en = {
        title: 'Clone Repository',
        action: 'Clone',
        urlLabel: 'Repository URL',
        urlPlaceholder: 'https://host/owner/repo.git',
        // The two supported URL syntaxes side by side (· separates them). The
        // syntax itself is Latin in every locale; the zh value adds the Chinese
        // lead-in so the explanation is localised even though the example is not.
        urlFormatHint: 'https://host/owner/repo.git · git@host:owner/repo.git',
        destinationLabel: 'Destination',
        destinationPlaceholder: 'D:\\projects\\repo',
        browse: 'Browse…',
        pickTitle: 'Choose clone destination',
        shallow: 'Shallow clone',
        shallowDesc: 'Fetch limited history instead of the full repository',
        depthLabel: 'Depth',
        // The recursion switch. The description says what git actually does, including the
        // part a user would otherwise discover later: `--recurse-submodules` follows a
        // submodule's own submodules too (measured — probe60 `A1` reached a grandchild), so
        // the copy must not imply "just the direct ones". The second sentence states the
        // failure contract (D53④): an unreachable child is reported, not fatal, which is the
        // reason this option is safe to offer at all.
        submodules: 'Clone submodules',
        submodulesDesc:
          'Also clone the repositories this one references, including their own submodules. One that cannot be reached is reported afterwards instead of losing the clone.',
        useCredential: 'This repository needs a credential',
        useCredentialDesc: 'Ask git with a username and password or token instead of the terminal prompt',
        username: 'Username',
        token: 'Password or token',
        credentialOnceHint: 'Used for this clone only and never stored: there is no repository yet to hold a session, so the next clone or push will ask again.',
        credentialRequired: 'Enter both a username and a password or token',
        required: 'Enter a URL and a destination',
        done: 'Cloned into {{name}}',
        // Partial-clone report (D53②/D53④). A recursive clone whose child is unreachable still
        // leaves an openable parent, so this is not a failure sentence — it says the repository
        // arrived and names the children that did not. These live in the screen catalogue, not
        // engineMessages, because `clone.done` (the matching success line) already lives here and
        // the two must stay worded as a pair; the check-i18n shadow rule forbids a second copy.
        // The scanner does read both keys from the engine (`summary_key` returns them from an
        // if/else), so a future engineMessages entry here fails the shadow audit rather than
        // quietly shadowing this one.
        // Deliberately no count and no 「全部」: git's stderr is not the tree's truth (a recursion
        // can abort on one child and leave a second hollow without naming it, probe60 `B1`), so
        // the headline names what git reported and points at the panel for the full picture.
        partial: 'Cloned into {{name}}, but some submodules are missing:',
        partialEntry: '{{path}} — from {{url}}',
        partialBare: '{{path}}',
        // A child git named only by an absolute path this app could not tie to the destination
        // (the strip was unprovable, e.g. `…/repo-backup/child` blamed on `…/repo`): counted so
        // the notice cannot quietly be shorter than the truth.
        partialUnnamed_one: 'one submodule Git could not locate under the destination',
        partialUnnamed_other: '{{count}} submodules Git could not locate under the destination',
        // The "what next" sentences. Which one fires is the engine's decision (`CloneResultDto
        // .repairRoute`, computed by `CloneOutcome::repair_route` against the destination's index),
        // and lib/cloneOps only maps it to copy. Panel membership is a property of the index, not of
        // the path's shape: `vendor/a` is a direct submodule and a real panel row (probe61
        // `F2`/`C`/`R`), while `child/deep` is not (`A2`) — the update port has no recursive switch.
        partialPanelHint: 'Open the Submodule tab, select these and run Update to fetch them.',
        partialNestedHint: 'These are nested inside another submodule; open that folder and fetch them there.',
        // Both kinds at once. One sentence covering both is deliberate: two lines would make the
        // user guess which of the listed folders each one is about, and the panel rows are exactly
        // the ones they can act on immediately.
        partialMixedHint:
          'For the ones listed in the Submodule tab, select them and run Update. The rest are nested inside another submodule — open that folder and fetch them there.',
        // Re-clone context (the failure dialog's damaged-scan follow-up opens this
        // dialog). The notice names the damaged folder by absolute path so the
        // untouched guarantee is checkable, and says plainly that the folder is
        // left as it is — the copy simply lands elsewhere. Deliberately no 「repair」
        // wording: this dialog clones a fresh copy and fixes nothing.
        recloneNotice: 'Re-cloning after a damage check. The folder below is left exactly as it is — this clone creates a separate new copy: {{path}}',
        // The degrade path: the remote could not be resolved (no remotes, several
        // but none named origin, or the remotes read itself failed). The engine
        // guessed nothing and neither does this line — it asks the user to type
        // the URL, because a wrong URL clones the wrong repository.
        recloneUrlUnknown: 'The remote address could not be determined — please fill it in by hand.',
        // The post-clone tab-close offer (explicit opt-in, unticked by default,
        // acted on only after the new copy is verified on disk). The description
        // says when the tab closes so ticking it is an informed choice, and the
        // damaged folder itself is never touched either way.
        closeDamagedTab: 'Close the damaged repository tab after the clone succeeds',
        closeDamagedTabDesc: 'Only the tab closes; the folder on disk stays exactly where it is.',
      };

export const clone_zh = {
        title: '克隆仓库',
        action: '克隆',
        urlLabel: '仓库地址',
        urlPlaceholder: 'https://host/owner/repo.git',
        // 同 en-US：两种受支持的地址写法并列。语法本身保持拉丁字符，中文值用中文
        // 引导语把「说明」本地化。
        urlFormatHint: '格式示例：https://host/owner/repo.git 或 git@host:owner/repo.git',
        destinationLabel: '目标目录',
        destinationPlaceholder: 'D:\\projects\\repo',
        browse: '浏览…',
        pickTitle: '选择克隆目标目录',
        shallow: '浅克隆',
        shallowDesc: '只获取有限历史，而不是完整仓库',
        depthLabel: '深度',
        // 同 en-US：递归开关。说明写清 git 实际会做什么，包含用户否则要事后才发现的一点：
        // `--recurse-submodules` 会连子模块自己的子模块一起跟进（实测 probe60 `A1` 取到了孙
        // 级），所以文案不能暗示「只取直接子模块」。第二句写明失败契约（D53④）：某个子模块不
        // 可达只会被报告，不会毁掉这次克隆——这正是本开关可以放心提供的理由。
        submodules: '克隆子模块',
        submodulesDesc: '同时克隆本仓库引用的仓库，包括它们自己的子模块。无法访问的会在完成后列出，不会导致克隆失败。',
        useCredential: '该仓库需要凭据',
        useCredentialDesc: '用用户名与密码或令牌应答 Git 的认证请求，而不是依赖终端提示',
        username: '用户名',
        token: '密码或令牌',
        credentialOnceHint: '仅用于本次克隆，绝不会被保存：此时还不存在可以持有会话凭据的仓库，下次克隆或推送时仍会再次询问。',
        credentialRequired: '请同时填写用户名与密码或令牌',
        required: '请填写仓库地址与目标目录',
        done: '已克隆到 {{name}}',
        // 同 en-US：部分完成的克隆报告（D53②/D53④）。子模块不可达时父仓库照样能打开，所以
        // 这不是失败句——它说的是仓库已到、只是这几个子模块没到。放在屏幕文案而非
        // engineMessages：与它配对的 `clone.done` 已在此处，两句必须成对措辞，check-i18n 的
        // shadow 规则也不允许出现第二份。刻意不写数量、也不写「全部」：git 的 stderr 不等于
        // 工作区的真相（一个子模块失败可能连带让第二个变成空壳却不点名，probe60 `B1`），所以
        // 标题只说 git 报了哪些，完整情况指向子模块面板。
        partial: '已克隆到 {{name}}，但缺少以下子模块：',
        partialEntry: '{{path}} —— 来源 {{url}}',
        partialBare: '{{path}}',
        // 同 en-US：git 只用一个无法确认属于本目标目录的绝对路径点名的子模块。计入条数，让
        // 这条提示不会比事实更短。
        partialUnnamed_one: '另有 {{count}} 个子模块 Git 未能定位到目标目录内',
        partialUnnamed_other: '另有 {{count}} 个子模块 Git 未能定位到目标目录内',
        // 同 en-US：「接下来怎么办」用哪一句由引擎决定（`CloneResultDto.repairRoute`，
        // `CloneOutcome::repair_route` 拿目标目录的索引算出来的），lib/cloneOps 只负责映射成
        // 文案。是否在面板里取决于索引，而不是路径长什么样：`vendor/a` 是直接子模块、面板
        // 里有这一行（probe61 `F2`/`C`/`R`），`child/deep` 没有（`A2`）——更新端口没有递归开关。
        partialPanelHint: '打开「子模块」页签，选中这些条目后点「更新」即可获取。',
        partialNestedHint: '这些子模块嵌在另一个子模块内部，请打开那个目录后在其中获取。',
        // 同 en-US：两类同时出现。刻意合成一句：写两行会让用户自己猜列出的哪一条对应哪句，
        // 而面板里有的那几行正是可以马上动手的部分。
        partialMixedHint: '「子模块」页签里列出的那些，选中后点「更新」即可获取；其余的嵌在另一个子模块内部，请打开那个目录后在其中获取。',
        // 同 en-US：重克隆上下文（损坏检查后由失败对话框打开本对话框）。提示里给出
        // 损坏目录的绝对路径，「原目录不动」才是可核对的承诺而不是空口保证；通篇不写
        // 「修复」——本对话框只是克隆一份新的副本，不修复任何东西。
        recloneNotice: '这是完整性检查发现问题后的重新克隆。以下目录将原样保留，本次克隆只会新建一份独立的副本：{{path}}',
        // 同 en-US：降级路径。远程地址解析不出来（没有远程、有多个但都不是 origin，
        // 或读取远程本身失败）时引擎不猜、这行也不猜——请用户手工填写：填错地址等于
        // 克隆错仓库。
        recloneUrlUnknown: '未能确定远程地址，请手工填写。',
        // 同 en-US：克隆成功后的关闭原标签提议——显式勾选、默认不勾，且只有新副本
        // 确认落盘后才会执行。说明里写清只关标签、不动磁盘目录，勾选才是知情选择。
        closeDamagedTab: '克隆成功后关闭损坏仓库的标签页',
        closeDamagedTabDesc: '只关闭标签页；磁盘上的目录原样保留。',
      };

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const clone_zhTW = {
  title: "克隆倉庫",
  action: "克隆",
  urlLabel: "倉庫地址",
  urlPlaceholder: "https://host/owner/repo.git",
  urlFormatHint: "格式示例：https://host/owner/repo.git 或 git@host:owner/repo.git",
  destinationLabel: "目標目錄",
  destinationPlaceholder: "D:\\projects\\repo",
  browse: "瀏覽…",
  pickTitle: "選擇克隆目標目錄",
  shallow: "淺克隆",
  shallowDesc: "只獲取有限歷史，而不是完整倉庫",
  depthLabel: "深度",
  submodules: "克隆子模組",
  submodulesDesc: "同時克隆本倉庫引用的倉庫，包括它們自己的子模組。無法訪問的會在完成後列出，不會導致克隆失敗。",
  useCredential: "該倉庫需要憑據",
  useCredentialDesc: "用使用者名稱與密碼或令牌應答 Git 的認證請求，而不是依賴終端提示",
  username: "使用者名稱",
  token: "密碼或令牌",
  credentialOnceHint: "僅用於本次克隆，絕不會被儲存：此時還不存在可以持有會話憑據的倉庫，下次克隆或推送時仍會再次詢問。",
  credentialRequired: "請同時填寫使用者名稱與密碼或令牌",
  required: "請填寫倉庫地址與目標目錄",
  done: "已克隆到 {{name}}",
  partial: "已克隆到 {{name}}，但缺少以下子模組：",
  partialEntry: "{{path}} —— 來源 {{url}}",
  partialBare: "{{path}}",
  partialUnnamed_other: "另有 {{count}} 個子模組 Git 未能定位到目標目錄內",
  partialPanelHint: "開啟「子模組」頁籤，選中這些條目後點「更新」即可獲取。",
  partialNestedHint: "這些子模組嵌在另一個子模組內部，請開啟那個目錄後在其中獲取。",
  partialMixedHint: "「子模組」頁籤裡列出的那些，選中後點「更新」即可獲取；其餘的嵌在另一個子模組內部，請開啟那個目錄後在其中獲取。",
  recloneNotice: "這是完整性檢查發現問題後的重新克隆。以下目錄將原樣保留，本次克隆只會新建一份獨立的副本：{{path}}",
  recloneUrlUnknown: "未能確定遠端地址，請手工填寫。",
  closeDamagedTab: "克隆成功後關閉損壞倉庫的標籤頁",
  closeDamagedTabDesc: "只關閉標籤頁；磁碟上的目錄原樣保留。",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const clone_jaJP = {
  title: "リポジトリをクローン",
  action: "クローン",
  urlLabel: "リポジトリ URL",
  urlPlaceholder: "https://host/owner/repo.git",
  urlFormatHint: "https://host/owner/repo.git · git@host:owner/repo.git",
  destinationLabel: "保存先",
  destinationPlaceholder: "D:\\projects\\repo",
  browse: "参照…",
  pickTitle: "クローン先の保存フォルダーを選択",
  shallow: "浅いクローン",
  shallowDesc: "リポジトリ全体ではなく有限の履歴だけ取得します",
  depthLabel: "深さ",
  submodules: "サブモジュールもクローン",
  submodulesDesc: "このリポジトリが参照するリポジトリを、それ自身のサブモジュールも含めてクローンします。到達できないものは、クローンを失う代わりに後で報告されます。",
  useCredential: "このリポジトリには資格情報が必要です",
  useCredentialDesc: "ターミナルのプロンプトの代わりに、ユーザー名とパスワードまたはトークンで git に渡します",
  username: "ユーザー名",
  token: "パスワードまたはトークン",
  credentialOnceHint: "このクローンにのみ使い、保存しません: セッションを保持するリポジトリがまだ無いため、次のクローンまたはプッシュで再び尋ねられます。",
  credentialRequired: "ユーザー名と、パスワードまたはトークンの両方を入力してください",
  required: "URL と保存先を入力してください",
  done: "{{name}} にクローンしました",
  partial: "{{name}} にクローンしましたが、一部のサブモジュールがありません:",
  partialEntry: "{{path}} — {{url}} 由来",
  partialBare: "{{path}}",
  partialUnnamed_other: "git が保存先配下で場所を特定できなかったサブモジュール {{count}} 個",
  partialPanelHint: "サブモジュール タブを開いてこれらを選択し、「更新」を実行すると取得できます。",
  partialNestedHint: "これらは別のサブモジュールの入れ子内にあるため、そのフォルダーを開いてそこで取得してください。",
  partialMixedHint: "サブモジュール タブに一覧されるものは、選択して「更新」を実行してください。残りは別のサブモジュールの入れ子内にあるため、そのフォルダーを開いてそこで取得してください。",
  recloneNotice: "破損チェック後の再クローンです。下のフォルダーはそのまま残し、このクローンでは別の新コピーを作成します: {{path}}",
  recloneUrlUnknown: "リモート アドレスを特定できませんでした——手動で入力してください。",
  closeDamagedTab: "クローン成功後に破損リポジトリのタブを閉じる",
  closeDamagedTabDesc: "閉じるのはタブだけで、ディスク上のフォルダーはそのまま残ります。",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const clone_koKR = {
  title: "저장소 클론",
  action: "클론",
  urlLabel: "저장소 URL",
  urlPlaceholder: "https://host/owner/repo.git",
  urlFormatHint: "https://host/owner/repo.git · git@host:owner/repo.git",
  destinationLabel: "대상",
  destinationPlaceholder: "D:\\projects\\repo",
  browse: "찾아보기…",
  pickTitle: "클론 대상 선택",
  shallow: "얕은(shallow) 클론",
  shallowDesc: "저장소 전체 대신 제한된 이력만 페치",
  depthLabel: "깊이",
  submodules: "서브모듈 클론",
  submodulesDesc: "이 저장소가 참조하는 저장소들을 자체 서브모듈까지 포함해 함께 클론합니다. 접근할 수 없는 것은 클론을 잃지 않고 나중에 보고됩니다.",
  useCredential: "이 저장소에는 자격 증명이 필요합니다",
  useCredentialDesc: "터미널 프롬프트 대신 사용자 이름과 암호 또는 토큰으로 git에 전달",
  username: "사용자 이름",
  token: "암호 또는 토큰",
  credentialOnceHint: "이 클론에만 사용하며 저장하지 않습니다: 세션을 담을 저장소가 아직 없어 다음 클론이나 푸시에서 다시 묻습니다.",
  credentialRequired: "사용자 이름과 암호 또는 토큰을 모두 입력하십시오",
  required: "URL과 대상을 입력하십시오",
  done: "{{name}}에 클론 완료",
  partial: "{{name}}에 클론했지만 일부 서브모듈이 없습니다:",
  partialEntry: "{{path}} — {{url}}에서",
  partialBare: "{{path}}",
  partialUnnamed_other: "Git이 대상 아래에서 찾지 못한 서브모듈 {{count}}개",
  partialPanelHint: "서브모듈 탭을 열어 이것들을 선택하고 업데이트를 실행해 페치하십시오.",
  partialNestedHint: "이것들은 다른 서브모듈 안에 중첩되어 있습니다. 그 폴더를 열어 거기서 페치하십시오.",
  partialMixedHint: "서브모듈 탭에 나열된 것은 선택해 업데이트를 실행하십시오. 나머지는 다른 서브모듈 안에 중첩되어 있습니다 — 그 폴더를 열어 거기서 페치하십시오.",
  recloneNotice: "손상 확인 후 다시 클론합니다. 아래 폴더는 그대로 두며 — 이 클론은 별도의 새 사본을 만듭니다: {{path}}",
  recloneUrlUnknown: "원격 주소를 확인할 수 없습니다 — 직접 입력하십시오.",
  closeDamagedTab: "클론이 성공하면 손상된 저장소 탭 닫기",
  closeDamagedTabDesc: "탭만 닫히며, 디스크의 폴더는 그대로 둡니다.",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const clone_deDE = {
  title: "Repository klonen",
  action: "Klonen",
  urlLabel: "Repository-URL",
  urlPlaceholder: "https://host/owner/repo.git",
  urlFormatHint: "https://host/owner/repo.git · git@host:owner/repo.git",
  destinationLabel: "Ziel",
  destinationPlaceholder: "D:\\projects\\repo",
  browse: "Durchsuchen …",
  pickTitle: "Klon-Ziel wählen",
  shallow: "Flaches Klon",
  shallowDesc: "Begrenzte Geschichte holen statt des vollständigen Repositories",
  depthLabel: "Tiefe",
  submodules: "Submodule klonen",
  submodulesDesc: "Auch die Repositories klonen, auf die dieses verweist, einschließlich ihrer eigenen Submodule. Ein nicht erreichbares wird hinterher gemeldet, statt das Klon zu verlieren.",
  useCredential: "Dieses Repository braucht einen Anmeldedatensatz",
  useCredentialDesc: "git nach Benutzername und Passwort oder Token fragen, statt über die Terminal-Eingabeaufforderung",
  username: "Benutzername",
  token: "Passwort oder Token",
  credentialOnceHint: "Wird nur für dieses Klon verwendet und nie gespeichert: Es gibt noch kein Repository, das eine Sitzung halten könnte, daher fragen das nächste Klon und der nächste Push erneut.",
  credentialRequired: "Geben Sie sowohl Benutzername als auch Passwort oder Token ein",
  required: "Geben Sie eine URL und ein Ziel ein",
  done: "Nach {{name}} geklont",
  partial: "Nach {{name}} geklont, aber einige Submodule fehlen:",
  partialEntry: "{{path}} — von {{url}}",
  partialBare: "{{path}}",
  partialUnnamed_one: "ein Submodul, das Git unter dem Ziel nicht finden konnte",
  partialUnnamed_other: "{{count}} Submodule, die Git unter dem Ziel nicht finden konnte",
  partialPanelHint: "Öffnen Sie den Submodul-Tab, wählen Sie diese aus und führen Sie „Aktualisieren“ aus, um sie zu holen.",
  partialNestedHint: "Diese liegen innerhalb eines anderen Submoduls; öffnen Sie diesen Ordner und holen Sie sie dort.",
  partialMixedHint: "Für die im Submodul-Tab aufgelisteten: wählen Sie sie aus und führen Sie „Aktualisieren“ aus. Die übrigen liegen innerhalb eines anderen Submoduls – öffnen Sie diesen Ordner und holen Sie sie dort.",
  recloneNotice: "Erneutes Klonen nach einer Schadensprüfung. Der folgende Ordner bleibt genau, wie er ist – dieses Klon erzeugt eine separate neue Kopie: {{path}}",
  recloneUrlUnknown: "Die Remote-Adresse konnte nicht bestimmt werden – bitte geben Sie sie von Hand ein.",
  closeDamagedTab: "Das Tab des beschädigten Repositories nach erfolgreichem Klon schließen",
  closeDamagedTabDesc: "Nur das Tab schließt; der Ordner auf der Platte bleibt genau, wo er ist.",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const clone_frFR = {
  title: "Cloner un dépôt",
  action: "Cloner",
  urlLabel: "URL du dépôt",
  urlPlaceholder: "https://host/owner/repo.git",
  urlFormatHint: "https://host/owner/repo.git · git@host:owner/repo.git",
  destinationLabel: "Destination",
  destinationPlaceholder: "D:\\\\projects\\\\repo",
  browse: "Parcourir…",
  pickTitle: "Choisir la destination du clone",
  shallow: "Clone superficiel",
  shallowDesc: "Récupérer un historique limité au lieu du dépôt complet",
  depthLabel: "Profondeur",
  submodules: "Cloner les sous-modules",
  submodulesDesc: "Cloner aussi les dépôts que celui-ci référence, y compris leurs propres sous-modules. Un sous-module injoignable est signalé ensuite au lieu de perdre le clone.",
  useCredential: "Ce dépôt a besoin d'un identifiant",
  useCredentialDesc: "Demander à git avec un nom d'utilisateur et un mot de passe ou jeton au lieu de l'invite du terminal",
  username: "Nom d'utilisateur",
  token: "Mot de passe ou jeton",
  credentialOnceHint: "Utilisé pour ce clone uniquement et jamais enregistré : il n'y a pas encore de dépôt pour garder une session ; le prochain clone ou la prochaine poussée redemanderont.",
  credentialRequired: "Saisissez à la fois un nom d'utilisateur et un mot de passe ou jeton",
  required: "Saisissez une URL et une destination",
  done: "Cloné dans {{name}}",
  partial: "Cloné dans {{name}}, mais certains sous-modules manquent :",
  partialEntry: "{{path}} — depuis {{url}}",
  partialBare: "{{path}}",
  partialUnnamed_one: "un sous-module que Git n'a pas pu localiser sous la destination",
  partialUnnamed_other: "{{count}} sous-modules que Git n'a pas pu localiser sous la destination",
  partialPanelHint: "Ouvrez l'onglet Submodule, sélectionnez-les et exécutez Mettre à jour pour les récupérer.",
  partialNestedHint: "Ceux-ci sont imbriqués dans un autre sous-module ; ouvrez ce dossier et récupérez-les là-bas.",
  partialMixedHint: "Pour ceux listés dans l'onglet Submodule, sélectionnez-les et exécutez Mettre à jour. Les autres sont imbriqués dans un autre sous-module — ouvrez ce dossier et récupérez-les là-bas.",
  recloneNotice: "Re-clonage après un contrôle de dommages. Le dossier ci-dessous reste exactement tel quel — ce clone crée une nouvelle copie séparée : {{path}}",
  recloneUrlUnknown: "L'adresse du remote n'a pas pu être déterminée — veuillez la saisir à la main.",
  closeDamagedTab: "Fermer l'onglet du dépôt endommagé après la réussite du clone",
  closeDamagedTabDesc: "Seul l'onglet se ferme ; le dossier sur disque reste exactement où il est.",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const clone_esES = {
  title: "Clonar repositorio",
  action: "Clonar",
  urlLabel: "URL del repositorio",
  urlPlaceholder: "https://host/owner/repo.git",
  urlFormatHint: "https://host/owner/repo.git · git@host:owner/repo.git",
  destinationLabel: "Destino",
  destinationPlaceholder: "D:\\projects\\repo",
  browse: "Examinar…",
  pickTitle: "Elegir el destino de la clonación",
  shallow: "Clone superficial",
  shallowDesc: "Extraer un historial limitado en lugar del repositorio completo",
  depthLabel: "Profundidad",
  submodules: "Clonar submódulos",
  submodulesDesc: "Clonar también los repositorios a los que este hace referencia, incluidos sus propios submódulos. Uno que no sea alcanzable se informa después en lugar de perder la clonación.",
  useCredential: "Este repositorio necesita una credencial",
  useCredentialDesc: "Preguntar a git con usuario y contraseña o token en lugar del aviso de la terminal",
  username: "Usuario",
  token: "Contraseña o token",
  credentialOnceHint: "Se usa solo para esta clonación y nunca se guarda: todavía no hay un repositorio que albergue una sesión, por lo que la próxima clonación o envío volverá a preguntar.",
  credentialRequired: "Escriba usuario y contraseña o token",
  required: "Escriba una URL y un destino",
  done: "Clonado en {{name}}",
  partial: "Clonado en {{name}}, pero faltan algunos submódulos:",
  partialEntry: "{{path}} — de {{url}}",
  partialBare: "{{path}}",
  partialUnnamed_one: "un submódulo que Git no pudo localizar bajo el destino",
  partialUnnamed_other: "{{count}} submódulos que Git no pudo localizar bajo el destino",
  partialPanelHint: "Abra la pestaña Submódulo, selecciónelos y ejecute Actualizar para extraerlos.",
  partialNestedHint: "Están anidados dentro de otro submódulo; abra esa carpeta y extráigalos allí.",
  partialMixedHint: "Para los listados en la pestaña Submódulo, selecciónelos y ejecute Actualizar. Los demás están anidados dentro de otro submódulo: abra esa carpeta y extráigalos allí.",
  recloneNotice: "Re-clone tras una comprobación de daños. La carpeta de abajo se deja tal cual — esta clonación crea una copia nueva aparte: {{path}}",
  recloneUrlUnknown: "No se pudo determinar la dirección remota — escríbala usted a mano.",
  closeDamagedTab: "Cerrar la pestaña del repositorio dañado después de que la clonación tenga éxito",
  closeDamagedTabDesc: "Solo se cierra la pestaña; la carpeta del disco queda exactamente donde está.",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const clone_ruRU = {
  title: "Клонировать репозиторий",
  action: "Клонировать",
  urlLabel: "URL репозитория",
  urlPlaceholder: "https://host/owner/repo.git",
  urlFormatHint: "https://host/owner/repo.git · git@host:owner/repo.git",
  destinationLabel: "Назначение",
  destinationPlaceholder: "D:\\projects\\repo",
  browse: "Обзор…",
  pickTitle: "Выберите папку назначения клона",
  shallow: "Поверхностное (shallow) клонирование",
  shallowDesc: "Получить ограниченную историю вместо всего репозитория",
  depthLabel: "Глубина",
  submodules: "Клонировать подмодули",
  submodulesDesc: "Также клонировать репозитории, на которые ссылается этот, включая их собственные подмодули. Недоступный будет упомянут по завершении вместо потери клона.",
  useCredential: "Этому репозиторию нужны учётные данные",
  useCredentialDesc: "Ответить git именем пользователя и паролем или токеном вместо запроса в терминале",
  username: "Имя пользователя",
  token: "Пароль или токен",
  credentialOnceHint: "Используется только для этого клонирования и никогда не сохраняется: репозитория, который мог бы хранит сеанс, ещё нет, поэтому при следующем клонировании или отправке спросят снова.",
  credentialRequired: "Введите и имя пользователя, и пароль или токен",
  required: "Введите URL и папку назначения",
  done: "Клонировано в {{name}}",
  partial: "Клонировано в {{name}}, но некоторые подмодули отсутствуют:",
  partialEntry: "{{path}} — из {{url}}",
  partialBare: "{{path}}",
  partialUnnamed_one: "подмодуль, который Git не смог найти в папке назначения",
  partialUnnamed_few: "{{count}} подмодуля, которые Git не смог найти в папке назначения",
  partialUnnamed_many: "{{count}} подмодулей, которые Git не смог найти в папке назначения",
  partialUnnamed_other: "{{count}} подмодулей, которые Git не смог найти в папке назначения",
  partialPanelHint: "Откройте вкладку «Подмодули», выберите их и выполните «Обновить», чтобы получить.",
  partialNestedHint: "Они вложены внутрь другого подмодуля; откройте ту папку и получите их там.",
  partialMixedHint: "Для перечисленных на вкладке «Подмодули» выберите их и выполните «Обновить». Остальные вложены внутрь другого подмодуля — откройте ту папку и получите их там.",
  recloneNotice: "Повторное клонирование после проверки повреждений. Папка ниже остаётся ровно как есть — это клонирование создаст отдельную новую копию: {{path}}",
  recloneUrlUnknown: "Удалённый адрес определить не удалось — заполните его вручную.",
  closeDamagedTab: "Закрыть вкладку повреждённого репозитория после успешного клонирования",
  closeDamagedTabDesc: "Закрывается только вкладка; папка на диске остаётся ровно там, где была.",
};
