# ai-git

<p align="left">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <strong>日本語</strong>
</p>

JetBrains IDEA の Git ツールウィンドウをモデルにしたデスクトップ Git クライアント。
基本原則は **「Git を書き直さない。Git を使う体験だけを書き直す」**。
Rust エンジン（gix + libgit2 + システムの `git`）、Tauri v2 シェル、React フロントエンド。
製品・設計仕様は [DESIGN.md](DESIGN.md)（中国語）を参照。本ファイルはプロジェクトの概要と
ビルド／実行方法を中心に説明します。

## なぜ作るのか

JVM ベースのクライアントは、ネイティブシェルでは不要な起動時間とメモリを消費します。
本プロジェクトは初日から厳格なパフォーマンス予算を設定し、CI でこれを検証します：

| 予算 | 目標 |
| --- | --- |
| 起動から操作可能になるまで | < 300 ms |
| アイドル時の常駐メモリ | < 150 MB |
| 10 万ファイルのリポジトリで `git status` | < 2 s |
| 100 万コミットのログ検索 | < 100 ms |

## 機能（ロードマップ進行中。詳細は DESIGN.md §2）

- IDEA 風の Commit ツールウィンドウ：変更ツリー、Amend、Stash、ロールバック
- 仮想化・差分ステータスの増分更新に対応したサイドバイサイド Diff ビューア
- Git Log ツールウィンドウ：ブランチグラフ、コミットリスト、コミット詳細
- リポジトリのマルチタブ、ブランチピッカー（checkout / update / push / compare）
- 認証情報をディスクに書き込まない資格情報処理
- CI で検証できないリリースゲートの手順は `docs/` を参照

## インターフェース

レイアウトは IDEA の Git ツールウィンドウに準拠：左に Commit ツールウィンドウ、
中央に Diff ビューア、下に Git Log ツールウィンドウ、その下にステータスバーを配置。

![メインウィンドウ](assets/screenshots/main.png)

### Commit ツールウィンドウ（左）

変更ツリーはステージ済み／未ステージ／未追跡にグループ化され、ファイル単位の
コミット含めチェックボックス、ロールバックと Stash、Amend 切替、
コミットメッセージ履歴と AI 生成メッセージに対応。

![コミットパネル](assets/screenshots/commit-panel.png)

### Diff ビューア（中央）

サイドバイサイド／ユニファイド表示、単語レベルのハイライト、hunk ナビゲーション、
hunk 単位の次回コミットへの含め、インライン編集、3Way 競合解決、画像 Diff。
パンくずバーでパスセグメントへジャンプできます。

![Diff ビューア](assets/screenshots/diff-view.png)

### Git Log（下）

左にブランチツリー（ローカル／リモート／タグ）、グラフレール付きの仮想化
コミットリスト、ref／著者／日付／パスのフィルタとハッシュ検索、
変更ファイルツリー付きのコミット詳細ペイン。タブで Stash、ワークツリー、
サブモジュール、LFS もカバー。

![Git ログ](assets/screenshots/log-graph.png)

### 設定

外観（テーマ、言語、スケール、フォントサイズ、密度、コントラスト）、Git の動作、
Diff オプション、外部ツール、更新チャネル、プライバシー、リポジトリ別上書き。
資格情報はディスクに書き込みません。

![設定](assets/screenshots/settings.png)
## 動作環境

- Rust（`rust-toolchain.toml` を参照）。Windows では MSVC ツールチェーン
- Node.js 20+ と npm
- `PATH` に登録されたシステムの `git`（ネットワーク操作とフックはこれを経由します）
- Windows の WebView2 ランタイム（Windows 11 ではプリインストール済み）

## ディレクトリ構成

| パス | 内容 |
| --- | --- |
| `core/` | Git エンジン：`api` / `app` / `domain` / `ports` / `adapters`（DESIGN.md 4.12） |
| `src-tauri/` | Tauri v2 シェル：IPC コマンド、設定、シングルインスタンス、スケジューラ |
| `ui/` | React 18 + TypeScript + Ant Design 5 のフロントエンド |
| `bench/` | パフォーマンス計測と予算（DESIGN.md 3） |
| `docs/` | CI で観測できないリリースゲート手順（DESIGN.md 3、決定 D37） |

## 開発

```bash
npm ci --prefix ui
npm run dev --prefix ui            # Vite が :1450 で起動
cargo run -p ai-git-app            # Tauri ウィンドウが開発サーバーを読み込む
```

フロントエンドをビルドして埋め込むこともできます（開発サーバー不要）：

```bash
npm run build --prefix ui
cargo build -p ai-git-app --features custom-protocol
```

## ゲート

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
npm run typecheck --prefix ui
npm run check-i18n --prefix ui
npm run check-bindings --prefix ui
npm run build --prefix ui
```

`check-i18n` は、Rust クレートが発行しうるすべてのエンジンメッセージキーが
`en-US` と `zh-CN` の両方にコピーされているか検証します（DESIGN.md 決定 D28）。

DTO を変更した後、TypeScript バインディングを再生成する方法：

```bash
cargo test -p ai-git-app export_typescript_bindings
npm run check-bindings --prefix ui
```

## パッケージング

```bash
npm run build --prefix ui
npx tauri build                                  # DESIGN.md 4.11 に従いインストーラ生成
npx tauri build --no-bundle                      # 実行ファイルのみ
```

署名、自動アップデート、macOS の公証パイプラインは DESIGN.md 4.11 に記載されており、
本リポジトリではまだ組み込まれていません。

## ライセンス

Apache License 2.0 または MIT ライセンス（選択可、`Cargo.toml` の workspace メタデータを参照）の
いずれかの下で配布されます。