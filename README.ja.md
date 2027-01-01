<p align="center">
  <img src="./assets/app-icon.png" width="112" height="112" alt="git-desktop ロゴ" />
</p>

<h1 align="center">git-desktop</h1>

<p align="center"><strong>JetBrains IDEA の Git ツール ウィンドウをモデルにしたデスクトップ Git クライアント。</strong></p>

<p align="center">
  <a href="https://github.com/keiskeies/git-desktop/releases">リリース</a> ·
  <a href="https://github.com/keiskeies/git-desktop/issues">Issue</a> ·
  <a href="https://github.com/keiskeies/git-desktop/security/advisories/new">脆弱性を報告</a>
</p>

<p align="center">
  <img src="https://img.shields.io/github/v/release/keiskeies/git-desktop?style=flat-square&amp;label=version&amp;color=orange" alt="バージョン" />
  <img src="https://img.shields.io/badge/Rust-1.96-000?style=flat-square&amp;logo=rust" alt="Rust 1.96" />
  <img src="https://img.shields.io/badge/Tauri-2-24C8D8?style=flat-square&amp;logo=tauri" alt="Tauri 2" />
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-blue?style=flat-square" alt="プラットフォーム：Windows、macOS、Linux" />
  <img src="https://img.shields.io/badge/UI%20languages-9-blue?style=flat-square" alt="UI 言語：9" />
  <img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square" alt="ライセンス：MIT OR Apache-2.0" />
</p>

**言語：** [English](./README.md) | [简体中文](./README.zh-CN.md) | **日本語**

**ナビゲーション：** [ハイライト](#ハイライト) · [インターフェース](#インターフェース) · [ダウンロード](#ダウンロード) · [ソースから実行](#ソースから実行) ·
[セキュリティモデル](#セキュリティモデル) · [Star 履歴](#star-履歴)

---

<p align="center">
  <img src="./assets/screenshots/main-overview.png" width="960" alt="git-desktop のメインウィンドウ：上部バー、左の Commit ツールウィンドウ、中央の Diff ビューア、下の Git Log、ステータスバー。番号付き注釈 1〜5" />
  <br />
  <sub>実行中のアプリの画面です——ダークテーマ、中国語 UI、デモリポジトリ名は <code>ai-test</code>。番号 1〜5 は本 README 用に後から付けたものです。</sub>
</p>

<p align="center">
  <a href="https://github.com/keiskeies/git-desktop/releases/latest"><strong>v0.1.0 をダウンロード</strong></a>
</p>

Git を初めて覚えたのは IDEA の中だった、という人は少なくありません。
左の Commit ツールウィンドウ、中央の Diff エディタ、下の Git Log ツールウィンドウ、
上部バーのブランチポップアップ、Ctrl+K のようなショートカット——そんな Git の
使い方はもう手に染みついています。git-desktop は、その使い方を高速で単体完結する
デスクトップアプリとして作り直します。

基本原則は **「Git を書き直さない。Git を使う体験だけを書き直す」**。
Git の意味論は Rust エンジン（gix、libgit2、システムの git）に任せ、インターフェースは
IDEA の情報密度、ドッキング型のツールウィンドウ、キーボード中心の作法を引き継ぎます。
製品・エンジニアリング仕様は [DESIGN.md](DESIGN.md)（中国語）にあります。本ファイルでは
画面を見ながら、ビルド・テスト・実行の方法を説明します。

## なぜ git-desktop なのか

| IDEA での Git の習慣 | git-desktop での実現 |
| --- | --- |
| コミットは**ドッキングされたツールウィンドウ**。コードを覆うダイアログではない | Commit ウィンドウを左に常駐させ、中央で Diff を開き、下に Log を置く。ファイルを選んでコミットしても文脈を失わない。 |
| **チェンジリストはツリー**。フラットなファイル一覧ではない | 変更をステージ済み／未ステージ／未追跡にグループ化し、ディレクトリ（Ctrl+P）かモジュール（Ctrl+M）単位で整理。三状態チェックボックスと淡色の無視ファイル。 |
| **Diff はエディタの中** | Diff は中央のタブで開き、パンくず、単語レベルハイライト、hunk チェックボックス、インライン編集を備える。 |
| **履歴もツールウィンドウ** | Log は下部ドックに常駐。ブランチツリー、グラフレール、フィルタ、コミット詳細に加え、Stash・Worktree・Submodule・LFS タブ。 |
| **ブランチ名がコマンド** | 上部バーのブランチ名をクリックすると、checkout、新規ブランチ／タグ、名前変更、削除、pull、push、fetch、upstream、remote、比較まで一つのメニューに。 |
| **キーボードが主経路** | Ctrl+K、Ctrl+Shift+K、Ctrl+T、Ctrl+F、Ctrl+W。さらにコマンドパレット（Ctrl+Shift+P）、ショートカット一覧（?）、そしてすべてのリストでのキーボード移動。 |
| **部屋を整える** | テーマ、言語、スケール、フォントサイズ、密度、コントラスト、Git と Diff の動作、外部ツール、保護されたブランチ、更新、リポジトリ別の上書きを設定で。 |

JVM ベースの IDE が便利なのは、こうした環境がすでに整っているからです。一方で、
ネイティブシェルには不要な起動時間とメモリの負担も背負っています。git-desktop は
ワークフローを残しつつ、初日から厳格なパフォーマンス予算を設けています。すべての
数字が CI で同じように検証されるわけではないので、下表は各行の検証方法も示します
（DESIGN.md §3）：

| 予算 | 目標 | 検証方法 |
| --- | --- | --- |
| 起動から操作可能になるまで | < 300 ms | CI プロキシ `cold-open`（キャッシュ削除後のエンジン起動＋スケルトン初回描画）——文字どおりの webview TTI ではない |
| アイドル時の常駐メモリ | < 150 MB | CI 実測 `rss`——エンジンプロセスだけを測定し、webview プロセスは含まない |
| 10 万ファイルのリポジトリで `git status` | < 2 s | CI 実測 `status`（ウォームキャッシュ） |
| 100 万コミットのログ検索 | < 100 ms | CI プロキシ `log`——1000 行 1 ページの取得。60fps のスクロール自体は手動確認 |

DESIGN.md §3 の残りには、CI が確認できない webview 専用の 4 行があり、
`docs/manual-smoke-checklist.md` の手動スモークチェックリストだけで確認します：
クリックフィードバック 50 ms、テーマ切替 100 ms、レイアウトドラッグ 60fps、
言語切替 100 ms。`bench coverage` は 13 行すべての実測／プロキシ／手動の
分類を出力します。

## 概要

`6 プラットフォーム` · `9 UI 言語` · `47 パレット コマンド` · `19 キーボード ショートカット` · `9 ステップのツアー` · `13 パフォーマンス予算`

## 0.1.0 の新機能

0.1.0（2026-12-31）は最初の公開リリースです。上で説明した IDEA Git ウィンドウに加え、
Log、プッシュ ダイアログ、ガイド ツアーに対する一連の追随改善を積んでいます。

- **IDEA Git に近づいたログと履歴ツール。** グラフ オプションに **最初の親のみ表示** と **マージを表示しない** が加わりました。コミットのコンテキスト メニューには
  **メッセージ修正…**、**ここから対話型リベース…**、**Fixup**、**Squash 先…**、**選択したコミットを
  Squash**、**現在のブランチをここにリセット**、**ここまでをプッシュ** が並び、選択した範囲はまとめて比較・cherry-pick・revert
  できます。Squash、Fixup、Squash Into は検証済みの todo を組み立て、既存の対話型リベース ダイアログで確認します。**ハッシュ / ブランチ / タグへ移動**
  は読み込み済みの任意の ref へジャンプします。
- **範囲を選べるファイル履歴。** 現在の HEAD、ローカル ブランチ、リモート ブランチ、タグの上で 1 つのファイルをたどれます。2 つのリビジョンを比較し、1
  つのバージョンを取り出すこともでき、置き換えられるローカル変更を先に一覧し、任意で stash コピーを残せます。
- **ブランチ一覧の操作。** ブランチ一覧から **作業ツリーとの差分を表示** や **チェックアウトして «branch» の上にリベース…**
  を選べます。後者はブランチをチェックアウトし（必要ならローカル追跡ブランチを作成）、今いるブランチの上にリベースします。保護されたブランチはリベース先になりません。
- **作り直したプッシュ ダイアログ。** リモート ブランチ名をその場で編集できる 1 行のターゲット、`--force-with-lease` を使い保護されたブランチでは無効になる
  **強制プッシュ** 分割ボタン、**プッシュして上流を設定**、任意で有効にする **タグをプッシュ**（なし／すべて／現在のブランチ）、そして展開できる **プッシュするコミット**
  プレビュー（他人が書いたコミットに印を付けます）。
- **プッシュ拒否からの復帰。** リモートにまだ取得していないコミットがあるため拒否されたとき、**プッシュが拒否されました** ダイアログが
  **フェッチしてリベースし、プッシュ**、**フェッチしてマージし、プッシュ**、**更新してプッシュ**、**--force-with-lease で強制** を提示し、**この選択を記憶**
  と「次回は自動的に更新して再試行」も用意します。
- **保護されたブランチ。** 設定 → Git に 1 行 1
  パターンで書きます（例：`main`、`release/*`）。保護されたブランチでは、強制プッシュ、ブランチの削除（ローカル・リモート）、あらゆる方式のリセット、コミットの取り消し／破棄／メッセージ修正、対話型リベース、amend
  が禁止されます。普通のコミットはそのままできます。**このリポジトリ** タブでリポジトリごとに一覧を置き換えられます。
- **9 ステップのガイド ツアー。** ようこそ画面か、設定 → 外観 → インターフェース ツアー → **ガイドを見る** から起動します。設定を先に閉じてからメイン
  ウィンドウを指し、アンカーのないステップはスキップします。
- **リストのキーボード移動。** キーボードでリストを動くとき、現在の行はフォーカス枠ではなくアクティブ行の背景色で塗られ、IDEA のリスト ハイライトに揃います。
- **資格情報ヘルパーの失敗に名前が付きました。** `git` が credential helper を起動できないとき、push、fetch、pull、clone は
  `E_CREDENTIAL_HELPER_FAILED` で失敗し、`credential.helper` を確認するよう案内します。資格情報は送られていないので、ログイン
  ダイアログは開きません。
- **修正。** Diff の行番号の桁と hunk チェックボックスの位置合わせ。設定のエクスポートは、同じフォルダーの一時ファイルに書いて同期し、リネームで置くようになりました。

## ハイライト

### Commit ツールウィンドウ

ドッキングされた変更ツリー。三状態チェックボックス、ディレクトリ（Ctrl+P）／モジュール（Ctrl+M）別のグループ化、amend、コミットメッセージの履歴とテンプレート、コミット
オプション（Ctrl+O：Signed-off-by、GPG 署名、フック、作者）、Commit and Push、Diff プレビュー付きのロールバック、stash、パッチのエクスポート。✨ の
AI メッセージ生成ボタンはこのバージョンでは存在するものの無効で、ツールチップがそう告げます。

### Diff ビューア

サイドバイサイドとユニファイドの 2 つの表示。空白の扱いは **無視しない** から **書式の変更を無視** まで、さらに **空白を表示**。ハイライト
レベル（行、単語、分割変更、文字）、変更間の移動、hunk 単位のコミット取り込み、インライン編集（Ctrl+S）、ブロック単位のコンフリクト エディタ、画像 Diff、Git Blame
注釈、ファイル履歴、ステージ済みとローカルの比較。

### Git Log と履歴

ローカル／リモート／タグのブランチ ツリー、キャンバス描画のグラフ レール、仮想化コミット リスト、ブランチ・ユーザー・日付・パス・正規表現のフィルタ、ハッシュ検索、グラフ オプションの
**最初の親のみ表示** と **マージを表示しない**、IDEA の右クリック
メニューに似たメニュー（Diff、比較、チェックアウト、ここでブランチ／タグ作成、cherry-pick、revert、メッセージ修正、対話型リベース、fixup、squash、リセット、ここまでプッシュ）、そして選択した範囲への一括操作。Stash、Worktree、Submodule、LFS
のタブも同じドックに並びます。

### プッシュ、フェッチ、マージ

Push はダイアログです。編集できる 1 行のターゲット、`--force-with-lease` を使う強制プッシュの分割ボタン、任意のタグ プッシュ、コミット
プレビューを備えます。リモートがプッシュを拒否したときの復帰ダイアログは、リベース、マージ、更新してプッシュ、force-with-lease
を提示し、選択をこのリポジトリまたはグローバルの既定として記憶できます。保護されたブランチは強制プッシュ、削除、リセット、メッセージ修正、リベース、amend を拒みます。

### シェル：ツアー、パレット、ショートカット

複数リポジトリのタブ、作り直した IDEA のブランチ ポップアップ、47
コマンドのパレット（Ctrl+Shift+P）、ショートカット一覧（?）、リストでのキーボード移動。コマンドラインは小さな取り決めに従います：`git-desktop .`、`git-desktop
<path>`、`git-desktop clone <url>`、`git-desktop --new-window`。2 回目の起動は、動いているウィンドウに新しいタブを開きます。

### Git はそのまま Git

1 つのエンジンの裏に 3 つの経路があります。**gix** は読み取り（隔離して開くので、ホストの設定や `GIT_*` 環境変数は入り込みません）、**libgit2**
は書き込み（インデックス、コミット、チェックアウト、マージ、ブランチ、タグ、stash、リセット）、**システムの git** は git
自身に任せるべき操作——リベース、cherry-pick、revert、`reset --keep`、`apply --3way`——と、インデックスや HEAD
に一切触れないネットワーク同期（push、fetch、pull、リモート管理）を担当します。引数は常に配列で渡し、シェルは経由しません。Session
モードの認証情報はこのプロセスのメモリにだけ留まり、アプリのファイルやログには書きません。既定の Keyring モードは git の credential helper
に渡し、システムのキーチェーンに保存するかディスクに書くかは helper が決めます。リポジトリのフックと実行可能な設定は、信頼するまで無効のままです。

機能仕様とロードマップの全体は DESIGN.md §2 を参照してください。

## インターフェース

> 以下のスクリーンショットはすべて実行中のアプリの画面です。ダークテーマ、
> 中国語 UI、デモリポジトリ名は `ai-test`。1 枚目にある番号だけは本 README 用に
> 後から付けたもので、残りはアプリそのままの表示です。撮影は 2026-12-22 で、
> 上で説明した 0.1.0 の追加（グラフ オプション、新しいプッシュ ダイアログ、9 ステップの
> ツアー）より前のものです。各画像に添えた文言はアプリ自身の表記です。

### メインウィンドウを一目で

1 枚の画面に IDEA のサーフェスが全部入っています。番号は下の表に対応します。

![メインウィンドウと番号付き注釈：1 上部バー、2 Commit ツールウィンドウ、3 Diff ビューア、4 Git Log、5
ステータスバー](assets/screenshots/main-overview.png)

| # | 領域 | 注釈が指すもの |
| :-: | --- | --- |
| 1 | **上部バー** | リポジトリタブ `ai-test`（閉じる ×、+ で別タブ）、ブランチ選択 `main`。右側に Fetch、Update、Commit Ctrl+K、Push、設定の歯車。 |
| 2 | **Commit ツールウィンドウ** | タイトル `提交`（Commit）。`未版本控制文件 2 个文件`（未追跡ファイル 2 件）のグループと行ごとのチェックボックス、`修补上次提交`（Amend）、`提交信息` 欄、`提交` / `提交并推送…` ボタン。 |
| 3 | **Diff ビューア** | コミットタブ `提交 08b4b88d: backend/app/modules/audit/models.py`、`2 处差异，已包含 2`（2 箇所の差分、2 件を含む）、`正在与第一父提交 08b4b88d 比较`（第 1 親 08b4b88d と比較中）、赤と緑の Python コード、hunk チェックボックス、`当前版本`（現在のバージョン）のチェック。 |
| 4 | **Git Log** | タブ `日志`（Log）、`贮藏`（Stash）、`工作区`（Worktree）、`子模块`（Submodule）、`LFS (大文件存储)`。ブランチツリー、グラフレール付きコミットリスト、フィルタ、コミット詳細。 |
| 5 | **ステータスバー** | 左にパンくず `ai-test › backend › app › modules › audit › models.py`。右に現在のブランチ `main`、`2 项变更`（2 件の変更）、Tasks。 |

番号なしの元の画面：[main.png](assets/screenshots/main.png)。

### ブランチメニュー

上部バーのブランチ選択は、作り直した IDEA のブランチポップアップです。
ブランチに関する操作を、ブランチ名から開くこの 1 つのメニューにまとめています。

![ブランチメニュー：checkout の一覧と、新規ブランチ、名前変更、削除、update、push、fetch、upstream の変更、新規タグ、リモート管理、比較、ブランチ名コピー、Log
で表示](assets/screenshots/branch-menu.png)

上から順に、画面には次が並びます。

- **checkout**（`检出`）——チェックアウト中の `main` にチェック、
  続いて `backup/pre-scrub-main`。
- **作成と整理** —— 新規ブランチ…、現在のブランチ名を変更…、ブランチを削除…、
  新規タグ…。
- **同期** —— 更新（プル）…、プッシュ…、取得、アップストリームを変更…、
  リモートを管理。
- **確認** —— 比較…、ブランチ名をコピー、Log で表示。

どの項目もいま開いているリポジトリに対するその場の操作で、別のブランチ管理
ダイアログを開く必要はありません。Log のサイドバーのブランチ一覧では、どのブランチにも
**作業ツリーとの差分を表示** と **チェックアウトして «branch» の上にリベース…** が
追加で使えます。

### Commit ツールウィンドウ（左）

左ドックを単独で切り出したのが `commit-panel.png` です。

![Commit ツールウィンドウ：ツールバー、未追跡ファイル一覧、Amend
チェックボックス、コミットメッセージ入力欄、コミットボタン](assets/screenshots/commit-panel.png)

読み方：

- タイトルは `提交`（Commit）。右上に `⋮` のその他メニュー。
- アイコンのツールバー：更新、ロールバック、stash、パッチのエクスポート、
  選択ファイルのプレビュー、表示オプション、展開／折りたたみ。
- 変更ツリー：`未版本控制文件 2 个文件` の下に
  `browser-screenshots/...` の 2 ファイル。左の箱が含めるかどうかの
  チェックボックス、右の `U` がステータス。
- `修补上次提交`（Amend last commit）はオプション付き。時計アイコンは
  コミットメッセージ履歴、✨ は AI によるメッセージ生成、👤 はこのコミットの
  作者を選ぶボタン。
- `提交信息`（コミットメッセージ）欄と、`提交`・`提交并推送…`
  （Commit and Push…）の 2 つのボタン。

使い方は IDEA のチェンジリスト操作そのものです。ファイル（フォルダなら三状態の
チェックボックスで一部選択）を選んで次のコミットに入れるものを決め、Diff の
hunk チェックボックスならコードブロック単位で決められます。Ctrl+K でメッセージに
フォーカス、Ctrl+Enter でコミット、Ctrl+O でコミットオプション。表示オプションは
ディレクトリ／モジュールのグループ化を切り替え、無視ファイル（淡色・斜体）も
表示します。ロールバックは実行前に Diff をプレビューし、新規ファイルのローカル
コピーを同時に消すこともできます。stash で変更を退避、パッチをエクスポート… で
ステージ済みと未ステージの変更を 1 つの `.patch` にまとめ、プレビューで
選択ファイルを開きます。

メッセージ欄には履歴、テンプレートの挿入、コミットごとの作者指定があります。
✨ の AI ボタンはこのバージョンでは無効で、ツールチップが正直にそう告げます
（"AI message generation is not available in this version."）。

### Diff ビューア（中央）

![Diff ビューア：コミットタブ、ツールバー、パンくず、hunk
チェックボックス付きのサイドバイサイド差分、差分件数、現在のバージョンのチェックボックス](assets/screenshots/diff-view.png)

- アクティブなタブ：`提交 08b4b88d: backend/app/modules/audit/models.py`。
- ツールバー：`↑ ↓` 前／次の変更、`← →` Diff の戻る／進む、
  `双栏视图`（サイドバイサイド表示）、`不忽略`（空白：無視しない）、
  `高亮单词`（単語ハイライト）。そのあとに閉じる、履歴、編集、設定など
  の表示操作。
- パンくず：`08b4b88d backend / app / modules / audit / models.py`。
- `2 处差异，已包含 2` と `正在与第一父提交 08b4b88d 比较`。
  右の `当前版本` にチェックが入っています。
- Python の `AuditLog` モデル。行番号、hunk 見出し、赤い削除行と緑の追加行。
  追加ブロックごとにチェックボックスがあり、チェックした hunk が次のコミットに
  入ります。すみの `LF` は改行コードの表示。

同じビューアが、サイドバイサイド ビューアー／統一ビューアーの切り替え、空白メニュー
（無視しない、前後の空白を除去、空白を無視、空白と空行を無視、書式の変更を無視）と
空白を表示の切り替え、ハイライト レベル（行のハイライト、単語ハイライト、分割変更の
ハイライト、文字のハイライト、ハイライトしない）、差分ブロック間の移動、インライン
編集（Ctrl+S で編集中のファイルを保存）も担当します。未解決のコンフリクトは、
ブロックごとのコンフリクト エディタ（前／次のコンフリクトへ移動）で解決。画像 Diff と
Git Blame の注釈も同じ領域を使い、パンくずでパスをたどれます。ステージ済みとローカルの
比較… とファイル履歴もここで開き、Log から比較を開くと、ここに別タブで表示されます。

### Git ログ（下）

![Git ログ：ブランチツリー、グラフレール、コミットフィルタ、コミット詳細、および Stash / Worktree / Submodule / LFS
タブ](assets/screenshots/log-graph.png)

- タブ：`日志`（Log、選択中）、`贮藏`（Stash）、`工作区`（Worktree）、
  `子模块`（Submodule）、`LFS (大文件存储)`。
- 左側バー：`分支或标签`（ブランチまたはタグ）検索欄、その下に
  `HEAD (当前分支)` → `本地`（Local：`main`、
  `backup/pre-scrub-main`）→ `远程`（Remote：`origin/main`）→ タグ。
- リスト上部：`文本或哈希`（テキストまたはハッシュ）検索欄、条件チップ
  `.* Cc`（正規表現）、`分支`（ブランチ）、`用户`（ユーザー）、
  `日期`（日付）、`路径`（パス）、件数 `724 个提交`（724 commits）、
  更新／一時停止などの操作。
- 各行はグラフレール、ref バッジ（`main`）、コミットメッセージ、作者
  `TestPilot Dev`、時刻を描きます——たとえば 2026-12-20 17:57 の
  `feat(web): …`。
- 右の詳細ペイン：ref、作者、日付、変更ファイルツリー（`backend → app → modules →
  audit` の下に `models.py` と `services.py`、変更件数）、
  コミットメッセージ。

Log はナビゲーションの中心です。コミットを選んで右で変更ファイルを読み、
ブランチ、ユーザー、日付、パスで絞り込み、ハッシュの一部を入力し、2 つのコミットを
Diff ビューアで比較できます。リストは仮想化され、グラフレールはキャンバス描画。
だから上の 100 万コミットの予算は願望ではなく製品の要件です。Stash、Worktree、
Submodule、LFS の各タブも同じ下部ドックに並んでいます。

0.1.0 から Log には IDEA 流の履歴ツールも載っています：**ハッシュ / ブランチ / タグへ移動**、
グラフ オプション **最初の親のみ表示** と **マージを表示しない**、コミットの右クリック
メニュー（差分を表示、ローカルと比較、ブランチと比較…、このリビジョンをチェックアウト、
ここで新規ブランチ…、ここで新規タグ…、Cherry-Pick、コミットを revert…、ハッシュをコピー、
メッセージ修正…、ここから対話型リベース…、Fixup、Squash 先…、現在のブランチをここに
リセット、ここまでをプッシュ…）、選択した範囲への一括操作、範囲を選べる
**ファイル履歴**。保護されたブランチを書き換える行や、コンフリクトで一時停止中の行は、
理由を表示して無効になります。

### 設定

![設定ダイアログ：外観タブにテーマ、言語、UI
スケール、フォントサイズ、密度、コントラスト。Git、Diff、外部ツール、動作、更新、プライバシー、リポジトリ別上書き、サードパーティ表示のタブ](assets/screenshots/settings.png)

**设置**（設定）ダイアログのタブは、外观（外観）、Git、Diff（差分）、
外部工具（外部ツール）、行为（動作）、更新（更新）、隐私（プライバシー）、
本仓库覆盖（このリポジトリ）、第三方声明（サードパーティ表示）です。

スクリーンショットは外観タブです。

- 主题（テーマ）：浅色（ライト）／深色（ダーク）／跟随系统（システムに従う）。
  语言（言語）：跟随系统。
- 界面缩放（UI スケール）100%（80–200%）と、界面字号（UI フォントサイズ）
  13 px（11–20 px）。
- 密度：紧凑（Compact）。对比度（コントラスト）：跟随系统／标准／高对比
  （システム／標準／ハイコントラスト）。
- `界面导览`（**インターフェース ツアー**）の欄と、そのボタン `看看引导`（**ガイドを見る**）。
- フッター：恢复默认／导入／导出／取消／保存（既定に戻す／インポート／
  エクスポート／キャンセル／保存）。グローバル設定は保存で即時反映され、
  リポジトリ別上書きは開いているリポジトリだけに効く旨の注記。

スクリーンショットの `界面导览` の下の説明は「メイン ウィンドウの 6 ステップ ツアーを
再生」という古い文言のままです。撮影が 9 ステップのツアーより前だからで、現在の説明は
ツアーをメイン ウィンドウに対して再生するという内容だけです。

設定は 2 つ目のアプリではなくダイアログです。見た目（テーマ、言語、スケール、
フォントサイズ、密度、コントラスト）を決めると、同じタブ列で Git の動作（更新戦略、
コミット オプション、フック、プッシュが拒否されたときの自動更新、**保護されたブランチ**）、
Diff オプション、外部ツール、更新チャネル、プライバシー、リポジトリ別上書き、
サードパーティ表示へ進めます。認証情報はアプリ独自の保管領域ではなく git の
helper に任せます：Session モードはメモリにだけ保持し（アプリのファイルやログには
書かない）、既定の Keyring モードは git の credential helper に渡すため、
システムのキーチェーンやディスクに保存される場合があります（DESIGN.md §4.10）。

### ガイド ツアー

ツアーは 9 ステップです。アンカーのないステップはスキップされます：

1. リポジトリを開く、またはクローンする
2. 現在いるブランチ
3. ステージしてからコミット
4. 変更を確かめてから残す
5. 履歴、および退避したもの
6. リポジトリが自らを報告する場所
7. 履歴を書き換えずにログを絞り込む
8. 履歴もメニューです
9. フェッチ、更新、プッシュの順に

### コマンドパレット

**Ctrl+Shift+P** で浮遊するコマンドパレットを開きます。ショートカットを忘れた
コマンドへ最短でたどり着く入口です。パレットは 47 コマンドを並べ、
ハッシュ / ブランチ / タグへ移動、ここから対話型リベース…、
Reflog を表示…、パッチを適用… なども含みます。

![コマンドパレット：入力欄と、リポジトリを開く／クローン／初期化／取得／全リモートを取得／更新（Ctrl+T）／プッシュ（Ctrl+Shift+K）／更新（F5）／ロールバック／stash
の行](assets/screenshots/command-palette.png)

- 検索欄のプレースホルダーは `输入命令…`（コマンドを入力…）。
- 見えている項目：打开仓库…（リポジトリを開く…）、克隆仓库…（クローン…）、
  初始化仓库…（初期化…）、获取（更新选项）…（取得（更新オプション）…）、
  获取全部远程（全リモートを取得）、更新（拉取）…（更新（プル）…）、推送…
  （プッシュ…）、刷新仓库（リポジトリを更新）、回滚变更…（変更をロールバック…）、
  贮藏变更…（変更を stash…）。
- ショートカットがあるコマンドは右にキーのバッジ、フッターには `命令面板`
  （コマンドパレット）。
- バッジはキー処理が読むのと同じショートカット表から来るので、押しても動かない
  キーをパレットが表示することはありません。

### キーボードショートカット一覧

文字を入力していないときに **?** を押すと、ショートカット一覧が開きます。
グループは 全局（グローバル）、视图（表示）、缩放（ズーム）、Diff 视图、提交（コミット）の
5 つです。

![キーボードショートカット一覧：グローバル、表示、ズーム、Diff ビュー移動、コミット。Esc で閉じる](assets/screenshots/shortcuts.png)

| グループ | 操作 | キー |
| --- | --- | --- |
| グローバル | コマンドパレットを開く | `Ctrl+Shift+P` |
| グローバル | プッシュ… | `Ctrl+Shift+K` |
| グローバル | 更新（プル）… | `Ctrl+T` |
| グローバル | リポジトリを更新 | `F5` |
| グローバル | 開いている Diff を閉じる、なければリポジトリタブを閉じる | `Ctrl+W` |
| グローバル | キーボードショートカット… | `?` |
| グローバル | 閉じたタブを開き直す | `Ctrl+Shift+T` |
| 表示 | コミットメッセージにフォーカス | `Ctrl+K` |
| 表示 | ログ検索にフォーカス | `Ctrl+F` |
| 表示 | ディレクトリ別にグループ化 | `Ctrl+P` |
| 表示 | モジュール別にグループ化 | `Ctrl+M` |
| ズーム | 拡大 | `Ctrl++` または `Ctrl+=` |
| ズーム | 縮小 | `Ctrl+-` |
| ズーム | ズームをリセット | `Ctrl+0` |
| Diff ビュー | 戻る | `←` |
| Diff ビュー | 進む | `→` |
| Diff ビュー | 編集中のファイルを保存 | `Ctrl+S` |
| コミット | コミットオプション | `Ctrl+O` |
| コミット | 変更をコミット | `Ctrl+Enter` |

Esc でダイアログを閉じます。各行はキー処理が実際に配分するのと同じ
ショートカット表から描画されるので、一覧と動作は必ず一致します。

## ダウンロード

すべてのビルドはリリース ページに並びます：
[github.com/keiskeies/git-desktop/releases](https://github.com/keiskeies/git-desktop/releases/latest)。
**v0.1.0** は 2026-12-31 に公開されました。

| プラットフォーム | ファイル |
| --- | --- |
| Windows x64 — NSIS インストーラー | `git-desktop_0.1.0_x64-setup.exe` |
| Windows x64 — MSI | `git-desktop_0.1.0_x64_en-US.msi` |
| Windows arm64 — NSIS インストーラー | `git-desktop_0.1.0_arm64-setup.exe` |
| Windows arm64 — MSI | `git-desktop_0.1.0_arm64_en-US.msi` |
| macOS Intel（macOS 13.0+） | `git-desktop_0.1.0_x64.dmg` |
| macOS Apple シリコン（macOS 13.0+） | `git-desktop_0.1.0_aarch64.dmg` |
| Linux x86_64 — Debian / Ubuntu | `git-desktop_0.1.0_amd64.deb` |
| Linux x86_64 — Fedora / openSUSE | `git-desktop-0.1.0-1.x86_64.rpm` |
| Linux x86_64 — ポータブル AppImage | `git-desktop_0.1.0_amd64.AppImage` |
| Linux arm64 — Debian / Ubuntu | `git-desktop_0.1.0_arm64.deb` |
| Linux arm64 — Fedora / openSUSE | `git-desktop-0.1.0-1.aarch64.rpm` |
| Linux arm64 — ポータブル AppImage | `git-desktop_0.1.0_aarch64.AppImage` |

各リリースには `SHA256SUMS.txt`、CycloneDX SBOM（`sbom.cdx.json`）、GitHub の
ビルド来歴の証明（build provenance attestations）、`latest.json`、そしてアプリ内
アップデーターが使う `.sig` 署名も含まれます。アップデーターのアーカイブは、
macOS の `.app.tar.gz` と、AppImage、NSIS、MSI の各バンドルです。

**ビルドにはコード署名がありません。** Windows の SmartScreen がインストーラーに警告を
出すことがあります（詳細情報 → 実行）。macOS の Gatekeeper は、隔離フラグを外すまで
アプリを拒否します：

```bash
xattr -cr "/Applications/git-desktop.app"
```

**更新。** リリース ビルドには、リリース時にエンドポイントと minisign 公開鍵が
組み込まれたアプリ内アップデーターが付きます。開発ビルドとソース ビルドには
独自の更新チャネルがありません。ダウンロードした更新は、提示される前に minisign
署名で検証され、**インストールして再起動** を押すまで何もインストールされません——
Windows ではインストーラーが引き継ぎ、このウィンドウは閉じます。AppImage、Windows の
NSIS / MSI、macOS の `.app` はアプリ内で更新され、`.deb` と `.rpm` のコピーは
システムのパッケージ マネージャーが管理していると表示します。設定 → 更新 で
**更新の確認**（自動で、最大 24 時間に 1 回／依頼したときだけ／行わない、行わない場合は
サーバーに一切接続しません）と **リリース チャネル**（安定版／ベータ版）を選べます。
ベータ版はプレリリースを受け入れますが、今はプロビジョニングされたエンドポイントが
1 つの一覧だけなので、両方のチャネルは同じリリース フィードを読みます。

## ソースから実行

### 動作環境

- Rust 1.96.0（`rust-toolchain.toml` で固定）。Windows では MSVC ツールチェーン
- Node.js 20+ と npm（CI は Node 24）
- `PATH` に登録されたシステムの `git`（ネットワーク操作とフックはこれを経由します）
- Windows の WebView2 ランタイム（Windows 11 ではプリインストール済み）

### 開発ビルド

```bash
git clone https://github.com/keiskeies/git-desktop.git
cd git-desktop
npm ci --prefix ui
npm run dev --prefix ui            # Vite が 127.0.0.1:1450 で起動
cargo run -p git-desktop-app       # Tauri ウィンドウが開発サーバーを読み込む
```

フロントエンドをビルドして埋め込むこともできます（開発サーバー不要）：

```bash
npm run build --prefix ui
cargo build -p git-desktop-app --features custom-protocol
```

### Linux の依存関係

Debian / Ubuntu でビルドするには Tauri のシステム ライブラリが必要です。
CI のワークフローでは次でインストールします：

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf rpm
```

### Windows でのビルド

workspace 全体のビルドには cargo と同じシェルに MSVC 環境が必要なので、上の
コマンドは `vcvars64.bat` を先に実行したことを前提にしています（Developer
Prompt なら既に満たされています）。テストバイナリ内の Git 操作が `sh.exe`／
フックのエラーで失敗する場合は、workspace の target ディレクトリが原因なのが
よくあります。`CARGO_TARGET_DIR` をローカルボリュームの短いパス
（`set CARGO_TARGET_DIR=C:\ct`）にしてビルドし直してください。

### リリースのパッケージング

```bash
npm run build --prefix ui
cargo install tauri-cli --version "^2" --locked
cargo tauri build                                  # このプラットフォーム向けのインストーラー
cargo tauri build --no-bundle                      # 実行ファイルのみ
cargo tauri build --no-bundle --config '{"build":{"beforeBuildCommand":""}}'   # UI ビルド済みのとき。CI の使い方
```

リリースビルドは `.github/workflows/release.yml` を使います。`v<version>` タグ
（`src-tauri/tauri.conf.json` の version と一致する必要があります）を push すると、
preflight のあと 6 プラットフォームのターゲット（Windows x64 / arm64 の NSIS + MSI、
macOS x64 / arm64 の DMG、Linux x64 / arm64 の deb・rpm・AppImage）をビルドし、
updater アーカイブに署名し、`latest.json`、`SHA256SUMS.txt`、CycloneDX SBOM、
来歴の証明を書き出して、**下書き** の GitHub Release を作ります。手動の
`workflow_dispatch` は既定で preflight のみ（`dry_run: true`）で、チェックを外すと
ビルドをリハーサルしますが公開はしません。下書きは候補成果物が
`docs/manual-smoke-checklist.md` の A 群と B 群に合格してから公開します。

ワークフローにはリポジトリ変数 `UPDATER_PUBKEY` と `UPDATER_ENDPOINTS`、secret
`TAURI_SIGNING_PRIVATE_KEY`（キーにパスワードがある場合は
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` も）が必要です。Windows と macOS のコード署名の
secret は任意で、現在は設定されていないため、公開されたバイナリは未署名です。
v0.1.0 は 2026-12-31 にこのワークフローでビルド・公開されました。署名、公証、手順の
全体は [docs/release.md](docs/release.md)（中国語）にあります。

## セキュリティモデル

- **認証情報。** 既定の Keyring モードは、あなたの git credential helper（`git config --get-all credential.helper`
  で確認）に委ねます。アプリ独自の保管領域はなく、秘密情報が OS のキーチェーンに入るかディスクに書かれるかは helper が決めます。Session
  モードはプロセスのメモリにだけ秘密情報を保ち、`Zeroizing` のバッファーで包みます。アプリのファイルや設定ドキュメントには書きません。ログに秘密情報が出ることもありません。
- **リポジトリの信頼。** 実行可能な Git
  の設定とフック——`core.sshCommand`、`core.hooksPath`、`diff.external`、filter、credential helper、および
  `diff.`、`merge.`、`pager.`
  の各プレフィックス——は読み取り専用の操作では無効のままです。これらを持つリポジトリは制限された状態で開き、明示的に信頼するまで書き込み操作で実行されません（ダイアログに見つかったキーが並びます）。gix
  の読み取り経路はリポジトリを隔離して開くので、ホストのシステム／グローバル設定や `GIT_*` 環境変数は入り込みません。
- **シェルを経由しない。** システムの git は引数の配列で呼び、シェル文字列にはしません。`GIT_TERMINAL_PROMPT=0`、`LC_ALL` / `LC_MESSAGES` /
  `LANG=C`、Windows では `CREATE_NO_WINDOW` を付けます。アプリ自身が動かす操作ではほとんどのフックを抑止しますが、`pre-push`
  は守りとして意図的に残し、強制プッシュは `--force-with-lease=<ref>:<expected-oid>` を使い、リモート ブランチが動いていれば中止します。
- **SSH ホスト キー。** 未知のホスト キーは接続を続ける前に確認を求め、キーが変わったときはより強い警告を出します。キーが `known_hosts`
  に書き込まれるのは、あなたが受け入れたときだけです。
- **テレメトリーなし。** アプリは何も収集せず、設定したリモートに対してあなたが始めたネットワーク操作以外は何も送りません。診断ログはマシン上に残り（プライバシー
  タブにそのフォルダーを表示）、サイズで切り替わります——1 ファイル 2 MiB、最大 5 ファイル、合計 10
  MiB——フィールドの上限とパスのマスクがあり、自動でアップロードされることはありません。
- **更新。** アップデーター プラグインが登録されるのは、リリース時に設定が組み込まれたビルドだけです。エンドポイントは HTTPS
  でなければならず、プログラムに組み込まれます。ダウンロードとインストールは別の手順で、ダウンロードしたファイルは提示前に minisign
  公開鍵で検証され、ボタンを押すまで何もインストールされません。
- **報告。** 脆弱性は [GitHub セキュリティ
  アドバイザリ](https://github.com/keiskeies/git-desktop/security/advisories/new) で非公開に報告してください。ボランティア
  プロジェクトなので、報奨金、サービス レベル契約、応答時間の保証はありません。完全な方針は [docs/SECURITY.md](docs/SECURITY.md) にあります。

## アーキテクチャ

```text
src-tauri/   git-desktop-app —— Tauri v2 シェル：IPC コマンド、設定、シングル インスタンス、
             ウィンドウ状態、アップデーター設定、診断ログ、スケジューラ、コマンドライン
core/        git-core —— エンジン
               api / app / domain / ports / adapters
               gix      読み取り経路（隔離して開き、SHA-256 リポジトリでも panic しない）
               git2     書き込み経路：インデックス、コミット、チェックアウト、マージ、ブランチ、タグ、stash、リセット
               cli      システム git のフォールバック読み取りとネットワーク同期（push、fetch、pull）
               fsread、pause、subprocess、modules、volume —— パス ガード、キャンセル、プロセス ツリー
ui/          git-desktop-ui —— React 18 + TypeScript + Ant Design 5 + Vite 6 + i18next（9 言語）
bench/       git-desktop-bench —— パフォーマンス用フィクスチャと DESIGN.md §3 の予算
docs/        セキュリティ方針、リリース手順、手動スモーク チェックリスト、ライセンス監査
```

| パス | 内容 |
| --- | --- |
| `core/` | Git エンジン：`api` / `app` / `domain` / `ports` / `adapters`（DESIGN.md 4.12） |
| `src-tauri/` | Tauri v2 シェル：IPC コマンド、設定、シングルインスタンス、スケジューラ |
| `ui/` | React 18 + TypeScript + Ant Design 5 のフロントエンド |
| `bench/` | パフォーマンス計測と予算（DESIGN.md 3） |
| `docs/` | CI で観測できないリリースゲート手順（DESIGN.md 3、決定 D37） |

`core/src/adapters` の 3 つの経路は、リポジトリではなく操作ごとに選ばれます。読み取りは
gix、ローカルの書き込みは libgit2、git 自身の意味論やネットワークが必要なものは
システムの `git` です。UI はリポジトリに直接触れません：Rust のコマンドを呼び出し、
`ui/src/api/types.ts` からワイヤ型を import します。この型と Rust の DTO の同期は
`check-bindings` が保ちます。

## テスト

```bash
# Rust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace

# UI
npm ci --prefix ui
npm run typecheck --prefix ui
npm run check-bindings --prefix ui
npm run check-i18n --prefix ui
npm run check-styles --prefix ui
npm run check-values --prefix ui
npm run check-pseudolocale --prefix ui
npm run check-citations --prefix ui
npm run check-coordinates --prefix ui
npm run check-tables --prefix ui
npm run licenses:check --prefix ui
npm test --prefix ui
npm run build --prefix ui
```

このチェックアウトでの最後の実行では、`npm test --prefix ui` が **1,595 件通過 / 0 件失敗**、
`cargo test --workspace` が **2,422 件通過 / 0 件失敗 / 1 件スキップ**（21 スイート）でした。

カバー範囲は次のとおりです。

- **実際のリポジトリとフィクスチャに対するエンジン**（`core/tests`、17 個の統合テスト ファイル）：app router、比較、編集経路、エンコーディング
  フィクスチャ、履歴順序の操作、ホスト キー、操作マトリクス、mainline post-spawn、octopus マージのフィクスチャ、panic ガード、実アダプター、リベースと
  undo、再クローンからの復帰、revert の部分選択、設定の一致、特殊なリポジトリ、サブモジュールのフィクスチャ。
- **UI の契約**（`ui/src/**/__tests__`）：i18n のキー解決、生成されたバインディング、スタイルと値のゲート、擬似ロケール、ツアーのステップ、リベース todo
  の検証、ref への移動、プッシュ プレビュー、リスト移動、更新ポリシーなど。
- **自己テスト付きのゲート
  スクリプト**：`check-bindings`、`check-i18n`、`check-styles`、`check-values`、`check-pseudolocale`、およびリポジトリ
  レベルの `check-citations`、`check-coordinates`、`check-tables`、`check-csp`、`check-metrics` は
  `--self-test` を受け付け、注入したフィクスチャでルールが発火することを確かめます。

`check-i18n` は、Rust クレートが発行しうるすべてのエンジン メッセージ キーが 9 言語すべてに
コピーされているか（DESIGN.md 決定 D28）、および画面コピーのキーが解決できるかを検証します。
`check-bindings` は Rust のソースからすべての DTO／列挙型のワイヤ形状を（serde 自身の
改名ルールを適用して）再導出し、UI が実際に import する `ui/src/api/types.ts` と突き合わせます。
DTO を変更した後に TypeScript のバインディングを再生成する手順：

```bash
cargo test -p git-desktop-app export_typescript_bindings
npm run check-bindings --prefix ui
```

ゲートは GitHub Actions のワークフロー `.github/workflows/ci.yml` で実行されます：
windows-latest、ubuntu-22.04、macos-14 の `rust`、`ui build`、Windows と Linux の
`tauri build smoke`、`platform smoke`、メモリ ゲート、サプライ チェーン ゲート（lock の
取得元の固定、ベースライン化した勧告、再現可能な SBOM）、パフォーマンス ゲート。
`.github/workflows/bench.yml` は `ci.yml` が扱わない DESIGN.md §3 の行を実行し、
nightly ワークフローはベンチマークと遅いプロパティ テストを繰り返します。これらワークフローの
状態はここでは主張しません：執筆時点で、`main` の最新の `ci.yml` 実行では
`rust (ubuntu-22.04)`、サプライ チェーン ゲート、パフォーマンス ゲートが失敗し
（`ui build`、`rust (windows-latest)`、メモリ ゲート、ドキュメント／ライセンス／CSP の
各ゲート、Windows と Linux の Tauri build smoke、Windows arm64 の smoke は成功、macOS の
ジョブはキャンセル）、`bench.yml` は成功、nightly はベンチの傾向と遅いプロパティ テストの
ジョブが失敗し、WebDriver のハーネスがまだないため UI E2E ジョブはスキップされています。
CI で観測できない手順は `docs/manual-smoke-checklist.md` にあります（DESIGN.md 決定 D37）。

### パフォーマンス計測

本文冒頭の予算は `bench` crate で検証します（release ビルド、共有の
`ubuntu-22.04` runner 上で 3 回中の最良値。しきい値はこのマシンクラス専用）。
各コマンドは、その行を実測するのか宣言済みのプロキシなのかを出力します：

```bash
cargo build --release -p git-desktop-bench
./target/release/bench status 100000        # 実測：ウォーム 10 万ファイル status < 2s
./target/release/bench incremental 100000   # 実測：エンジン側スコープ status < 300ms
./target/release/bench rss                  # 実測：エンジンプロセスの RSS < 150MB（webview なし）
./target/release/bench log 1000000          # 60fps スクロールのプロキシ：1000 行 1 ページ取得 < 100ms
./target/release/bench open 100000          # プロキシ open-warm（ウォームエンジン起動）で、起動 TTI ではない
./target/release/bench cold-open 100000     # 起動 TTI のプロキシ：キャッシュ削除後エンジン起動 + スケルトン初回描画
./target/release/bench diff 10000           # Diff 描画のプロキシ：gix 読み込み + Myers 計算（React 描画なし）
./target/release/bench switch 5             # リポジトリ切替のプロキシ：キャッシュ優先のエンジン再オープン（再描画なし）
./target/release/bench coverage             # 13 行すべて：実測／プロキシ／手動
```

`bench coverage` が分類の正典です（`DESIGN.md` §3）。webview 専用の 4 行——
クリックフィードバック < 50 ms、テーマ切替 < 100 ms、レイアウトドラッグ 60fps、
言語切替 < 100 ms——は CI では測れず、`docs/manual-smoke-checklist.md` の
手動スモークチェックリストで確認します。

## 既知の制限

- **公開されたビルドは未署名です。** Windows のインストーラーは SmartScreen の警告を出し、macOS のバンドルは署名も公証もされていません（「ダウンロード」の
  `xattr` コマンドを参照）。
- **AI によるコミットメッセージ生成は無効です。** コミット ツールウィンドウの ✨ ボタンは見えますが、このバージョンでは何もしません。
- **ネイティブのクラッシュ レポーターはありません。** React のエラー境界と報告の経路はありますが、クラッシュ ファイルを書く Rust の panic
  フックはありません。報告は切り替え制の診断ログと OS のクラッシュ記録に頼ります。
- **`post-commit` フックの失敗は警告で、エラーではありません。** コミットはすでに完了しているため、フックの失敗は記録して表示するだけで、巻き戻しません。
- **宣言した Rust バージョンと固定バージョンが異なります。** `Cargo.toml` は `rust-version = "1.85"`
  を宣言していますが、ツールチェーン、CI、リリース ビルドは 1.96.0 を使います。
- **システム git プロセスのキャンセル。** Windows ではプロセスの job object がツリー全体を終了しますが、Unix
  では直接の子プロセスだけをキャンセルするので、フックが起動したヘルパーは動き続けることがあります。
- **更新はアプリ内ビルドだけが対象です。** `.deb` と `.rpm` のコピーはシステムのパッケージ マネージャーに任せ、ポータブル ビルドとソース
  ビルドには更新チャネルがありません。ベータ チャネルは今のところ安定版と同じリリース フィードを読み、プレリリースを受け入れるだけです。
- **patch-id による cherry-pick 検出はありません。** Log は patch ID を計算しないので、「cherry-pick 済み」のフィルタや印はありません。
- **UI の E2E テストはまだありません。** nightly の UI E2E ジョブは WebDriver のハーネスができるまで手動起動の穴埋めです。UI の動作はユニット
  テスト、契約テスト、手動スモーク チェックリストで押さえています。
- **README は 9 言語のうち 3 言語だけです。** アプリ自体は 9 言語を同梱しています。本ファイル、`README.md`、`README.zh-CN.md` が翻訳済みの
  README です。
- **スクリーンショットはアプリより遅れています。** `assets/screenshots` の画像は 2026-12-22 のもので、最新の Log オプション、プッシュ ダイアログ、9
  ステップのツアーより前です。
- **一部の crate のライセンス確認は保留中です。** `docs/license-audit.md` には、ライセンスのメタデータを認識できなかった crate が 2
  つ、ローカルのライセンス本文が欠けている MPL-2.0 の crate が 1 つ記録されています。この監査はエンジニアリング上のレビューであり、法的な確認ではありません。

## Star 履歴

<a href="https://www.star-history.com/?repos=keiskeies%2Fgit-desktop&type=date&legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)"
srcset="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&theme=dark&legend=top-left"
/>
    <source media="(prefers-color-scheme: light)"
srcset="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&legend=top-left" />
    <img alt="Star History Chart"
src="https://api.star-history.com/chart?repos=keiskeies/git-desktop&type=date&legend=top-left" />
  </picture>
</a>

## リンク

- [リリース](https://github.com/keiskeies/git-desktop/releases)
- [Issue](https://github.com/keiskeies/git-desktop/issues)
- [脆弱性を報告](https://github.com/keiskeies/git-desktop/security/advisories/new)
- [セキュリティ方針](docs/SECURITY.md)
- [リリース手順](docs/release.md)（中国語）
- [手動スモーク チェックリスト](docs/manual-smoke-checklist.md)（中国語）
- [ライセンス監査](docs/license-audit.md)（中国語）
- [変更履歴](CHANGELOG.md)
- [DESIGN.md](DESIGN.md)（中国語）
- [IDEA Git プラグイン対比の監査と設計](docs/IDEA%20Git%20插件对标审计与优化设计.md)（中国語）
- [NOTICE](NOTICE)

## ライセンス

Apache License 2.0 または MIT ライセンス（選択可）——`MIT OR Apache-2.0` の下で
配布されます（`Cargo.toml` の workspace メタデータ、[LICENSE](LICENSE)、
[LICENSE-MIT](LICENSE-MIT)、[LICENSE-APACHE](LICENSE-APACHE)、[NOTICE](NOTICE) を参照）。

サードパーティのコンポーネントは `ui/src/data/third-party-rust.json`（642 個の crate）と
`ui/src/data/third-party-node.json`（85 パッケージ）に一覧されており、`Cargo.lock` と
`ui/package-lock.json` から生成され、`node scripts/licenses.mjs --check` で検証されます。
[docs/license-audit.md](docs/license-audit.md) はこれらのライセンスのエンジニアリング上の
レビューであり、法的意見でも法的確認でもありません。

---

<p align="center">このプロジェクトが役に立ったら、スターをいただけると嬉しいです。</p>
