/**
 * Copy for the `licenses` namespace (DESIGN.md 4.10 「许可证」 / §9 Q14).
 *
 * A commercial build has to ship a third-party notice list, and the honest place to
 * find it is inside the app: the shipped set is a function of `Cargo.lock` plus
 * `ui/package-lock.json`, so any copy of it outside the running build is already
 * suspect the moment a dependency changes.
 *
 * Kept non-empty for the same reason as `locales/appUpdate.ts`: the i18n gate only
 * harvests literals whose head is a namespace with at least one leaf, so an empty
 * namespace silently stops protecting every key under it.
 *
 * No licence name, version or SPDX id is written here. Those come from the generated
 * manifest (the data the page renders); restating a licence in translation files would
 * create a second source of truth that the generator cannot check.
 *
 * Key contract with the data layer (`lib/thirdParty.ts`):
 * - every `note.*` leaf below is addressed by a `noteKeys` value in the generated
 *   JSON (`licenses.note.<leaf>`), so renaming a leaf here without regenerating the
 *   manifests breaks the validator test (it accepts only `licenses.note.*` shapes)
 *   and the page shows a missing-key fallback;
 * - every `category.*` leaf is returned by `categoryKey()` — one leaf per licence
 *   category the generator can emit, kebab-case to match the data values verbatim;
 * - `{{placeholders}}` carry only values the data already knows (counts, hint
 *   version/expression); no licence identity is baked into any string.
 */

export const licenses_en = {
        // The row a user opens when they want the legal text of one dependency. The
        // label says "licence" rather than "license text" because the row expands in
        // place: it names what appears, not what the app did to produce it.
        licence: 'Licence',

        // Screen frame. Says what the list is (dependencies of THIS build) without
        // promising legal advice the app cannot give.
        title: 'Third-party notices',
        subtitle:
          'Everything this build links or bundles, derived automatically from the dependency lockfiles at build time.',

        // The filter box. Names exactly the fields `entryMatches` searches — package
        // name, version, and either licence spelling (SPDX expression or the raw
        // declared string) — a placeholder promising more would teach wrong habits.
        filterPlaceholder: 'Filter by package name, version or licence',
        // Zero-hit list: a normal state, not a failure — the manifests loaded fine,
        // this query simply matches nothing. Deliberately silent on unknown
        // licences: that is the banner's separate data-gap message.
        noResults: 'No package matches this filter',

        // The honesty banner. The count is data, not prose: an audit failure mode is
        // an omitted licence, so the unreviewed remainder is stated before it is asked for.
        unknownBanner:
          'The licence of {{count}} dependency could not be identified from the locked sources on this machine.',
        unknownHint:
          'These entries are locked but their exact package copies were not available when the notice list was generated. They stay listed as unknown until a networked dependency fetch re-runs the generator.',
        // Shown under an unknown row when another version of the same crate has a
        // known licence. Worded as a hint on purpose — it is not this version's grant.
        siblingHint: 'A different version of this package ({{version}}) declares {{spdx}}. This is a hint only, not this version\u2019s licence.',

        // Per-entry notes; the generator emits the key, this file decides what it says.
        note: {
                // This app's own workspace crates, included because the notice list
                // is every shipped component, not only foreign ones.
                self: 'Part of this application; the workspace declares its licence.',
                linkingException:
                  'Contains GNU GPL version 2 code with a linking exception. The exception permits linking it into this program, but its stated conditions apply \u2014 read the bundled licence text.',
                copyleftOption:
                  'One option of a licence choice is copyleft. The shipped build uses the package under its permissive options, but the copyleft option is part of the offer.',
                readException:
                  'Carries a licence exception that grants additional permissions. Read the exception text with the licence.',
                vendored: 'Contains licence texts of code vendored inside the package.',
                unknown: 'Licence not identified offline; see the notice list header.',
                licenseFileRef:
                  'The package declares a licence by file reference instead of a standard identifier; the referenced file is the authoritative text.',
        },

        // Group headings, ordered in the page from most to least constraining.
        category: {
                permissive: 'Permissive',
                'permissive-with-exception': 'Permissive, with an exception to read',
                'file-level-copyleft': 'File-level copyleft',
                'copyleft-option': 'Copyleft available as an option',
                'copyleft-with-linking-exception': 'GPL with linking exception',
                attribution: 'Attribution required',
                unknown: 'Not identified offline',
        },

        // DESIGN 4.10 cross-check strip: shows whether the dependency rows the design
        // document hand-lists are actually in the manifest, and how.
        headline: {
                title: 'Key declared licences (design cross-check)',
                present: 'Found as declared',
                expressionMismatch: 'Found \u2014 licence differs from the design note',
                absent: 'Not in this build\u2019s lockfiles',
        },

        // A font is not a lockfile dependency: no generated manifest can vouch for it,
        // so it gets a standing row until packaging ships its licence file.
        fontNote:
          'The interface font is a separately packaged asset, not a dependency; its licence ships alongside the font file.',
};

export const licenses_zh = {
        licence: '许可证',

        title: '第三方声明',
        subtitle: '本构建所链接或打包的全部内容，构建时由依赖锁定文件自动生成。',
        filterPlaceholder: '按包名、版本或许可证筛选',
        noResults: '没有符合筛选条件的包',

        unknownBanner: '有 {{count}} 个依赖的许可证无法在本机的锁定源码中确认。',
        unknownHint: '这些条目已被锁定，但生成声明时本机没有对应版本的包副本。在网络环境重新获取依赖并重新生成之前，它们保持「未知」状态。',
        siblingHint: '同名包的另一版本（{{version}}）声明为 {{spdx}}。这只是提示，并非本版本的许可证。',

        note: {
                self: '属于本应用自身；其许可证由工作区声明。',
                linkingException: '包含 GNU GPL 第 2 版代码及链接例外。例外允许将其链接进本程序，但须遵守其声明的条件——请阅读随附的许可证全文。',
                copyleftOption: '其多重许可选项中包含著佐权（copyleft）选项。本构建按其宽松选项使用该包，但 copyleft 选项属于许可要约的一部分。',
                readException: '带有授予额外权限的许可证例外，请与许可证一并阅读例外文本。',
                vendored: '包内附有随包引入代码的许可证文本。',
                unknown: '离线未能确认许可证；见声明列表顶部说明。',
                licenseFileRef: '该包以文件引用而非标准标识声明许可证；以被引用文件为权威文本。',
        },

        category: {
                permissive: '宽松许可',
                'permissive-with-exception': '宽松许可（含需阅读的例外）',
                'file-level-copyleft': '文件级著佐权',
                'copyleft-option': '提供 copyleft 选项',
                'copyleft-with-linking-exception': 'GPL 加链接例外',
                attribution: '需署名',
                unknown: '离线未确认',
        },

        headline: {
                title: '关键许可证（设计文档对照）',
                present: '与声明一致',
                expressionMismatch: '已找到——许可证与设计说明不一致',
                absent: '不在本构建的锁定文件中',
        },

        fontNote: '界面字体是随包资源而非依赖项，任何生成的清单都无法为其担保；其许可证随字体文件一并发布。',
};

/** zh-TW (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const licenses_zhTW = {
  licence: "許可證",
  title: "第三方宣告",
  subtitle: "本構建所連結或打包的全部內容，構建時由依賴鎖定檔案自動生成。",
  filterPlaceholder: "按包名、版本或許可證篩選",
  noResults: "沒有符合篩選條件的包",
  unknownBanner: "有 {{count}} 個依賴的許可證無法在本機的鎖定原始碼中確認。",
  unknownHint: "這些條目已被鎖定，但生成宣告時本機沒有對應版本的包副本。在網路環境重新獲取依賴並重新生成之前，它們保持「未知」狀態。",
  siblingHint: "同名包的另一版本（{{version}}）宣告為 {{spdx}}。這只是提示，並非本版本的許可證。",
  note: {
    self: "屬於本應用自身；其許可證由工作區宣告。",
    linkingException: "包含 GNU GPL 第 2 版程式碼及連結例外。例外允許將其連結進本程式，但須遵守其宣告的條件——請閱讀隨附的許可證全文。",
    copyleftOption: "其多重許可選項中包含著佐權（copyleft）選項。本構建按其寬鬆選項使用該包，但 copyleft 選項屬於許可要約的一部分。",
    readException: "帶有授予額外權限的許可證例外，請與許可證一併閱讀例外文本。",
    vendored: "包內附有隨包引入程式碼的許可證文本。",
    unknown: "離線未能確認許可證；見宣告列表頂部說明。",
    licenseFileRef: "該包以檔案引用而非標準標識宣告許可證；以被引用檔案為權威文本。",
  },
  category: {
    permissive: "寬鬆許可",
    "permissive-with-exception": "寬鬆許可（含需閱讀的例外）",
    "file-level-copyleft": "檔案級著佐權",
    "copyleft-option": "提供 copyleft 選項",
    "copyleft-with-linking-exception": "GPL 加連結例外",
    attribution: "需署名",
    unknown: "離線未確認",
  },
  headline: {
    title: "關鍵許可證（設計文件對照）",
    present: "與宣告一致",
    expressionMismatch: "已找到——許可證與設計說明不一致",
    absent: "不在本構建的鎖定檔案中",
  },
  fontNote: "介面字型是隨包資源而非依賴項，任何生成的清單都無法為其擔保；其許可證隨字型檔案一併發布。",
};

/** ja-JP (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const licenses_jaJP = {
  licence: "ライセンス",
  title: "サードパーティ製通知",
  subtitle: "このビルドがリンクまたは同梱するすべてを、ビルド時に依存関係のロックファイルから自動生成しています。",
  filterPlaceholder: "パッケージ名、バージョン、ライセンスで絞り込み",
  noResults: "この絞り込みに一致するパッケージはありません",
  unknownBanner: "{{count}} 個の依存関係のライセンスを、このマシンのロック済みソースから特定できませんでした。",
  unknownHint: "これらのエントリはロックされていますが、通知一覧の生成時に正確なパッケージのコピーが入手できませんでした。ネットワーク経由で依存関係を取得して生成器を再実行するまで、不明のまま一覧に残ります。",
  siblingHint: "このパッケージの別のバージョン（{{version}}）は {{spdx}} を宣言しています。これはヒントのみで、このバージョンのライセンスではありません。",
  note: {
    self: "このアプリの一部です。ワークスペースがライセンスを宣言しています。",
    linkingException: "リンキング例外付きの GNU GPL version 2 のコードを含みます。この例外は本プログラムへのリンクを許可しますが、明記された条件が適用されます——同梱のライセンス文をお読みください。",
    copyleftOption: "ライセンス選択の 1 つの選択肢が copyleft です。出荷ビルドは寛容な選択肢のもとで使用していますが、copyleft の選択肢もオファーの一部です。",
    readException: "追加の許諾を与えるライセンス例外を持っています。例外文をライセンスと併せてお読みください。",
    vendored: "パッケージ内に VENDORED したコードのライセンス文を含みます。",
    unknown: "オフラインではライセンスを特定できていません。通知一覧のヘッダーを参照してください。",
    licenseFileRef: "このパッケージは標準識別子ではなくファイル参照でライセンスを宣言しています。参照されたファイルが正文です。",
  },
  category: {
    permissive: "寛容型",
    "permissive-with-exception": "寛容型（読むべき例外あり）",
    "file-level-copyleft": "ファイル単位の copyleft",
    "copyleft-option": "選択肢として copyleft を提供",
    "copyleft-with-linking-exception": "リンキング例外付き GPL",
    attribution: "帰属表示が必要",
    unknown: "オフラインでは未特定",
  },
  headline: {
    title: "主要な宣言ライセンス（デザインとの突き合わせ）",
    present: "宣言どおり検出",
    expressionMismatch: "検出——ライセンスがデザイン上の記録と異なる",
    absent: "このビルドのロックファイルに存在しません",
  },
  fontNote: "インターフェースのフォントは依存関係ではなく個別にパッケージ化されたアセットで、そのライセンスはフォント ファイルと共に同梱されています。",
};

/** ko-KR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const licenses_koKR = {
  licence: "라이선스",
  title: "제삼고지 사항",
  subtitle: "이 빌드가 링크하거나 번들하는 모든 항목. 빌드 시 의존성 잠금 파일에서 자동으로 파생되었습니다.",
  filterPlaceholder: "패키지 이름, 버전 또는 라이선스로 필터",
  noResults: "이 필터와 일치하는 패키지가 없습니다",
  unknownBanner: "{{count}}개 의존성의 라이선스를 이 기기의 잠긴 소스에서 확인하지 못했습니다.",
  unknownHint: "이 항목들은 잠겨 있지만 고지 목록 생성 시 정확한 패키지 사본을 사용할 수 없었습니다. 네트워크가 있는 의존성 가져오기로 생성기를 다시 실행할 때까지 알 수 없음으로 남아 표시됩니다.",
  siblingHint: "이 패키지의 다른 버전({{version}})은 {{spdx}}를 선언합니다. 이는 단서일 뿐이며 이 버전의 라이선스가 아닙니다.",
  note: {
    self: "이 애플리케이션의 일부입니다. 작업 공간이 라이선스를 선언합니다.",
    linkingException: "링크 예외가 있는 GNU GPL 버전 2 코드를 포함합니다. 예외는 이 프로그램에 링크하는 것을 허용하지만, 명시된 조건이 적용됩니다 — 번들된 라이선스 전문을 읽으십시오.",
    copyleftOption: "라이선스 선택지 중 하나가 카피레프트입니다. 배포된 빌드는 관대한 선택지로 패키지를 사용하지만, 카피레프트 선택지는 제공의 일부입니다.",
    readException: "추가 권한을 부여하는 라이선스 예외를 포함합니다. 예외 전문을 라이선스와 함께 읽으십시오.",
    vendored: "패키지 안에 벤더링된 코드의 라이선스 텍스트를 포함합니다.",
    unknown: "오프라인에서 라이선스를 확인하지 못했습니다. 고지 목록 헤더를 참조하십시오.",
    licenseFileRef: "패키지가 표준 식별자 대신 파일 참조로 라이선스를 선언했습니다. 참조된 파일이 정본입니다.",
  },
  category: {
    permissive: "관대 라이선스",
    "permissive-with-exception": "관대 라이선스, 읽어할 예외 있음",
    "file-level-copyleft": "파일 단위 카피레프트",
    "copyleft-option": "선택지로서 카피레프트 가능",
    "copyleft-with-linking-exception": "링크 예외가 있는 GPL",
    attribution: "출처 표기 필요",
    unknown: "오프라인에서 확인 안 됨",
  },
  headline: {
    title: "주요 선언 라이선스(디자인 대조)",
    present: "선언된 대로 발견",
    expressionMismatch: "발견 — 라이선스가 디자인 노트와 다름",
    absent: "이 빌드의 잠금 파일에 없음",
  },
  fontNote: "인터페이스 글꼴은 별도 패키지의 자산이며 의존성이 아닙니다. 라이선스는 글꼴 파일과 함께 제공됩니다.",
};

/** de-DE (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const licenses_deDE = {
  licence: "Lizenz",
  title: "Drittanbieter-Hinweise",
  subtitle: "Alles, was dieser Build bindet oder bündelt, automatisch aus den Dependency-Lockfiles zur Build-Zeit abgeleitet.",
  filterPlaceholder: "Nach Paketname, Version oder Lizenz filtern",
  noResults: "Kein Paket passt zu diesem Filter",
  unknownBanner: "Die Lizenz von {{count}} Abhängigkeit(en) konnte aus den gesperrten Quellen auf diesem Rechner nicht ermittelt werden.",
  unknownHint: "Diese Einträge sind gesperrt, aber ihre exakten Paketkopien standen bei der Erzeugung der Hinweisliste nicht zur Verfügung. Sie bleiben als unbekannt geführt, bis ein netzwerkgestützter Dependency-Fetch den Generator erneut laufen lässt.",
  siblingHint: "Eine andere Version dieses Pakets ({{version}}) deklariert {{spdx}}. Das ist nur ein Hinweis, nicht die Lizenz dieser Version.",
  note: {
    self: "Teil dieser Anwendung; der Workspace deklariert ihre Lizenz.",
    linkingException: "Enthält Code der GNU GPL Version 2 mit einer Link-Ausnahme. Die Ausnahme erlaubt das Einbinden in dieses Programm, aber ihre genannten Bedingungen gelten – lesen Sie den mitgelieferten Lizenztext.",
    copyleftOption: "Eine Option einer Lizenzwahl ist Copyleft. Der ausgelieferte Build verwendet das Paket unter seinen permissiven Optionen, aber die Copyleft-Option ist Teil des Angebots.",
    readException: "Trägt eine Lizenz-Ausnahme, die zusätzliche Berechtigungen gewährt. Lesen Sie den Ausnahmetext zusammen mit der Lizenz.",
    vendored: "Enthält Lizenztexte von im Paket vendortem Code.",
    unknown: "Lizenz offline nicht ermittelt; siehe den Kopf der Hinweisliste.",
    licenseFileRef: "Das Paket deklariert eine Lizenz per Dateiverweis statt eines Standardkennzeichners; die referenzierte Datei ist der maßgebliche Text.",
  },
  category: {
    permissive: "Permissiv",
    "permissive-with-exception": "Permissiv, mit einer zu lesenden Ausnahme",
    "file-level-copyleft": "Copyleft auf Dateiebene",
    "copyleft-option": "Copyleft als Option verfügbar",
    "copyleft-with-linking-exception": "GPL mit Link-Ausnahme",
    attribution: "Namensnennung erforderlich",
    unknown: "Offline nicht ermittelt",
  },
  headline: {
    title: "Wichtige deklarierte Lizenzen (Design-Abgleich)",
    present: "Wie deklariert gefunden",
    expressionMismatch: "Gefunden – Lizenz weicht vom Designvermerk ab",
    absent: "Nicht in den Lockfiles dieses Builds",
  },
  fontNote: "Die Interface-Schrift ist ein separat gepacktes Asset, keine Abhängigkeit; ihre Lizenz wird zusammen mit der Schriftdatei ausgeliefert.",
};

/** fr-FR (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const licenses_frFR = {
  licence: "Licence",
  title: "Mentions tierces",
  subtitle: "Tout ce que cette version lie ou regroupe, dérivé automatiquement des fichiers de verrouillage des dépendances à la construction.",
  filterPlaceholder: "Filtrer par nom de paquet, version ou licence",
  noResults: "Aucun paquet ne correspond à ce filtre",
  unknownBanner: "La licence de {{count}} dépendance n'a pas pu être identifiée depuis les sources verrouillées sur cette machine.",
  unknownHint: "Ces entrées sont verrouillées mais leurs copies exactes de paquet n'étaient pas disponibles à la génération de la liste de mentions. Elles restent listées comme inconnues jusqu'à ce qu'une récupération de dépendances avec réseau relance le générateur.",
  siblingHint: "Une autre version de ce paquet ({{version}}) déclare {{spdx}}. Ceci est seulement une indication, pas la licence de cette version.",
  note: {
    self: "Fait partie de cette application ; l'espace de travail déclare sa licence.",
    linkingException: "Contient du code sous GNU GPL version 2 avec une exception de liaison. L'exception permet de le lier à ce programme, mais ses conditions énoncées s'appliquent — lisez le texte de licence fourni.",
    copyleftOption: "Une option d'un choix de licence est copyleft. La version livrée utilise le paquet sous ses options permissives, mais l'option copyleft fait partie de l'offre.",
    readException: "Porte une exception de licence qui accorde des permissions supplémentaires. Lisez le texte de l'exception avec la licence.",
    vendored: "Contient les textes de licence de code vendorisé à l'intérieur du paquet.",
    unknown: "Licence non identifiée hors ligne ; voir l'en-tête de la liste de mentions.",
    licenseFileRef: "Le paquet déclare une licence par référence à un fichier au lieu d'un identifiant standard ; le fichier référencé est le texte faisant foi.",
  },
  category: {
    permissive: "Permissive",
    "permissive-with-exception": "Permissive, avec une exception à lire",
    "file-level-copyleft": "Copyleft au niveau fichier",
    "copyleft-option": "Copyleft disponible comme option",
    "copyleft-with-linking-exception": "GPL avec exception de liaison",
    attribution: "Attribution requise",
    unknown: "Non identifiée hors ligne",
  },
  headline: {
    title: "Licences déclarées clés (contrôle croisé du design)",
    present: "Trouvé tel que déclaré",
    expressionMismatch: "Trouvé — la licence diffère de la note de design",
    absent: "Absent des fichiers de verrouillage de cette version",
  },
  fontNote: "La police de l'interface est une ressource empaquetée séparément, pas une dépendance ; sa licence accompagne le fichier de police.",
};

/** es-ES (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const licenses_esES = {
  licence: "Licencia",
  title: "Avisos de terceros",
  subtitle: "Todo lo que esta compilación enlaza o incluye, derivado automáticamente de los lockfiles de dependencias en el momento de la compilación.",
  filterPlaceholder: "Filtrar por nombre de paquete, versión o licencia",
  noResults: "Ningún paquete coincide con este filtro",
  unknownBanner: "La licencia de {{count}} dependencia no pudo identificarse a partir de las fuentes fijadas en esta máquina.",
  unknownHint: "Estas entradas están fijadas, pero sus copias exactas del paquete no estaban disponibles al generar la lista de avisos. Siguen listadas como desconocidas hasta que una recuperación de dependencias con red vuelva a ejecutar el generador.",
  siblingHint: "Una versión distinta de este paquete ({{version}}) declara {{spdx}}. Es solo una pista, no la licencia de esta versión.",
  note: {
    self: "Parte de esta aplicación; el espacio de trabajo declara su licencia.",
    linkingException: "Contiene código de GNU GPL versión 2 con una excepción de enlazado. La excepción permite enlazarlo a este programa, pero se aplican las condiciones que enuncia: lea el texto de la licencia incluido.",
    copyleftOption: "Una opción de una elección de licencia es copyleft. La compilación distribuida usa el paquete bajo sus opciones permisivas, pero la opción copyleft forma parte de la oferta.",
    readException: "Lleva una excepción de licencia que concede permisos adicionales. Lea el texto de la excepción junto con la licencia.",
    vendored: "Contiene textos de licencia de código incluido (vendored) dentro del paquete.",
    unknown: "Licencia no identificada sin conexión; vea la cabecera de la lista de avisos.",
    licenseFileRef: "El paquete declara su licencia mediante una referencia a archivo en lugar de un identificador estándar; el archivo referenciado es el texto autoritativo.",
  },
  category: {
    permissive: "Permisiva",
    "permissive-with-exception": "Permisiva, con una excepción que leer",
    "file-level-copyleft": "Copyleft a nivel de archivo",
    "copyleft-option": "Copyleft disponible como opción",
    "copyleft-with-linking-exception": "GPL con excepción de enlazado",
    attribution: "Requiere atribución",
    unknown: "No identificada sin conexión",
  },
  headline: {
    title: "Licencias declaradas clave (verificación de diseño)",
    present: "Encontrada como se declara",
    expressionMismatch: "Encontrada — la licencia difiere de la nota de diseño",
    absent: "No está en los lockfiles de esta compilación",
  },
  fontNote: "La fuente de la interfaz es un recurso empaquetado aparte, no una dependencia; su licencia se distribuye junto al archivo de fuente.",
};

/** ru-RU (generated by .tmp-i18n/merge-gen.mjs from the reviewed catalog). */
export const licenses_ruRU = {
  licence: "Лицензия",
  title: "Сторонние уведомления",
  subtitle: "Всё, что эта сборка линкует или включает, сгенерировано автоматически из файлов блокировки зависимостей на этапе сборки.",
  filterPlaceholder: "Фильтр по имени пакета, версии или лицензии",
  noResults: "Ни один пакет не совпадает с этим фильтром",
  unknownBanner: "Лицензию зависимостей в количестве {{count}} не удалось определить по заблокированным исходникам на этой машине.",
  unknownHint: "Эти записи зафиксированы, но их точные копии пакетов были недоступны при генерации списка уведомлений. Они остаются в списке как неизвестные, пока сетевая загрузка зависимостей не перезапустит генератор.",
  siblingHint: "Другая версия этого пакета ({{version}}) объявляет {{spdx}}. Это только подсказка, а не лицензия данной версии.",
  note: {
    self: "Часть этого приложения; рабочая область объявляет её лицензию.",
    linkingException: "Содержит код GNU GPL версии 2 с исключением на линковку. Исключение разрешает линковать его в эту программу, но заявленные им условия действуют — прочитайте приложенный текст лицензии.",
    copyleftOption: "Один из вариантов выбора лицензии является copyleft. Поставляемая сборка использует пакет по его разрешительным вариантам, но copyleft-вариант входит в предложение лицензии.",
    readException: "Содержит исключение лицензии, предоставляющее дополнительные разрешения. Читайте текст исключения вместе с лицензией.",
    vendored: "Содержит тексты лицензий кода, внесённого (vendored) внутрь пакета.",
    unknown: "Лицензия не определена в офлайне; см. шапку списка уведомлений.",
    licenseFileRef: "Пакет объявляет лицензию ссылкой на файл вместо стандартного идентификатора; авторитетным текстом является указанный файл.",
  },
  category: {
    permissive: "Разрешительная",
    "permissive-with-exception": "Разрешительная, с исключением для чтения",
    "file-level-copyleft": "Файловый copyleft",
    "copyleft-option": "Доступен copyleft-вариант",
    "copyleft-with-linking-exception": "GPL с исключением на линковку",
    attribution: "Требуется указание авторства",
    unknown: "Не определена в офлайне",
  },
  headline: {
    title: "Ключевые объявленные лицензии (сверка с дизайном)",
    present: "Найдено как объявлено",
    expressionMismatch: "Найдено — лицензия отличается от заметки в дизайне",
    absent: "Нет в файлах блокировки этой сборки",
  },
  fontNote: "Интерфейсный шрифт — отдельно упакованный ресурс, а не зависимость; его лицензия поставляется рядом с файлом шрифта.",
};
