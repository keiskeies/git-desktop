# 发布流程（release workflow）

日期：2026-12-23  
范围：`.github/workflows/release.yml`、`scripts/release/resolve-config.mjs`、`scripts/release/stage-updater.mjs`、`scripts/update-manifest.mjs`、`src-tauri/tauri.release.conf.json`、`scripts/supply-chain/sbom.mjs`  
性质：**操作手册 + 设计记录。流水线尚未在 GitHub 的托管 runner 上真实执行过**，见 §8 的「已验证 / 未验证」。

## 1. 这条流水线做什么

审计 D4/D5 的整改选择是「保留 updater 并补齐发布侧 provisioning」（不是移除 updater）：

- 打一个 `v<version>` 的 tag 后，在六个平台目标上构建并打包 git-desktop；
- 用 `TAURI_SIGNING_PRIVATE_KEY` 给 updater 可安装的产物签名，生成 `latest.json`（更新清单）与 `.sig` 伴生文件；
- 生成 `SHA256SUMS.txt`、CycloneDX SBOM、GitHub build provenance attestations；
- **创建一个草稿（draft）GitHub Release**，把上述文件全部附上；由人复验后再点发布。

流水线不替你决定发布。草稿之后的人工门槛见 §6。

## 2. 触发方式

`.github/workflows/release.yml` 有两个入口：

- **`push` 一个匹配 `v*` 的 tag**：跑 preflight → 6 平台构建 → 草稿 Release。
  preflight 会把 tag 去掉 `v` 前缀与 `src-tauri/tauri.conf.json` 的 `version` 比较，不一致直接失败。
  所以发版第一步是把 `Cargo.toml`（workspace）、`ui/package.json`、`src-tauri/tauri.conf.json` 的版本改成同一值，提交，再打 tag。
- **`workflow_dispatch`（手动运行）**：输入 `dry_run`，默认 `true`。
  默认只跑 preflight（workflow lint + 两个 release 脚本的 self-test + 仅 push 时的 tag/version 校验）。
  取消勾选 `dry_run` 会跑 6 平台构建并上传构建 artifacts，但 **publish 只在 tag push 时执行，手动运行永不创建 Release**。

tag 只在 `src-tauri` 的版本号上校验；`Cargo.toml` / `ui/package.json` 的同版本需要发版者自己保持（`scripts/check-version` 之类的门禁不存在，不要假设已经有）。

## 3. 一次性配置：GitHub variables 与 secrets

在仓库的 Settings → Secrets and variables → Actions 配置（也可以放进 GitHub Environment，但 workflow 目前没有写 `environment:`，用 environment 的话需要自己加上）。

**Variables（不是秘密）**

- `UPDATER_PUBKEY`：updater 公钥。可以是 base64 的 minisign 公钥，也可以是 `.pub` 文件的内容（`resolve-config.mjs` 也接受一个本机可读的 `.pub` 文件路径，但 runner 上一般直接贴内容）。缺它对 preflight 之后的构建步骤是硬失败。
- `UPDATER_ENDPOINTS`：JSON 数组，或每行一个 / 逗号分隔的 URL。必须 `https://`、有 host，占位符只认 `{{target}} {{arch}} {{current_version}} {{bundle_type}}`（校验镜像运行时 `core/src/domain/appupdate.rs` 的 `validate_endpoint`）。
  典型的稳定通道值是 `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`：`latest` 指向最近一次**已发布、非 prerelease** 的 Release；草稿阶段取不到它。
  prerelease（版本号含 `-`）不会被 GitHub 的 `releases/latest` 选中，需要单独提供一个 endpoint/通道来分发它的 `latest.json`。
- `WINDOWS_TIMESTAMP_URL`（可选）：Windows 安装包签名用的 RFC 3161 时间戳 URL（`signtool /tr`）。
- `WINDOWS_DIGEST_ALGORITHM`（可选）：Windows 签名摘要算法（`signtool /fd`，例如 `sha256`）。

**Secrets**

- `TAURI_SIGNING_PRIVATE_KEY`：updater 的 minisign 私钥（base64 文本）。**必须**；`bundle.createUpdaterArtifacts: true` 之后缺它 Tauri CLI 会硬失败。
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`：私钥口令；无口令的 key 也要配（空值，`--ci` 下缺省是空串）。
- `WINDOWS_CERTIFICATE`（可选）：base64 的 PFX 证书；不配则 Windows 安装包**不签名**（workflow 只打一行 `::warning::`）。
- `WINDOWS_CERTIFICATE_PASSWORD`（可选，但配了证书就必须配口令，否则 workflow 会 `throw` 失败）。
- `APPLE_CERTIFICATE`、`APPLE_CERTIFICATE_PASSWORD`（可选）：Developer ID Application 证书；不配则 macOS 产物**不签名**（只 warning，不失败）。
- `APPLE_SIGNING_IDENTITY`（可选）：证书的 common name；设置了它就必须同时有 `APPLE_CERTIFICATE`。
- `APPLE_ID`、`APPLE_PASSWORD`、`APPLE_TEAM_ID`（可选）：公证凭据。三者必须**同时**有或同时没有；只配一部分会被 workflow 直接打 `::error::` 失败，因为 Tauri 在缺 `TEAM_ID` 时会硬报 `MissingTeamId`。
- `GITHUB_TOKEN` 由 GitHub 自动注入，不需要配置。它只用于创建草稿 Release。

**如何生成 updater 密钥**（不要在仓库里留私钥）：

```bash
npx tauri signer generate --write-keys ~/.tauri/git-desktop.key --password <口令>
```

会在同一路径旁写出 `<path>.pub`。把 `.pub` 的内容（或 base64 形式）填进 `UPDATER_PUBKEY`，把 `.key` 的内容填进 `TAURI_SIGNING_PRIVATE_KEY`。私钥丢失或口令丢失后无法再签出可被客户端接受的更新包，这一点按 Tauri 的提示执行：备份离线保存。

**Windows 证书在 workflow 里怎么用**

设置了 `WINDOWS_CERTIFICATE` 时，Windows runner 会把 base64 解成临时 PFX，用 `Import-PfxCertificate` 导入当前用户证书库，取证书指纹写进 `GITHUB_ENV` 的 `WINDOWS_CERT_THUMBPRINT`（临时文件在 `finally` 中删除）。`resolve-config.mjs` 把它写进 release 用的 `bundle.windows.certificateThumbprint`（还带上 `WINDOWS_TIMESTAMP_URL` / `WINDOWS_DIGEST_ALGORITHM`）。

**macOS 凭据在 workflow 里怎么用**

macOS 的签名/公证凭据只在该作业里按「已配置才暴露」的规则写进 `GITHUB_ENV`：不会把空字符串写成 `APPLE_CERTIFICATE` 之类（Tauri 会把空串当成「需要导入证书」并失败，也会因为不完整的 APPLE_ID 组合硬失败）。

## 4. 构建矩阵与产物

六个目标（矩阵在 `.github/workflows/release.yml` 的 `build` job）：

- `windows-x86_64`：`windows-latest`，`x86_64-pc-windows-msvc`，bundles `nsis,msi`；
- `windows-aarch64`：`windows-11-arm`，`aarch64-pc-windows-msvc`，bundles `nsis,msi`；
- `macos-aarch64`：`macos-15`，`aarch64-apple-darwin`，bundles `app,dmg`；
- `macos-x86_64`：`macos-15-intel`，`x86_64-apple-darwin`，bundles `app,dmg`；
- `linux-x86_64`：`ubuntu-22.04`，`x86_64-unknown-linux-gnu`，bundles `deb,rpm,appimage`；
- `linux-aarch64`：`ubuntu-22.04-arm`，`aarch64-unknown-linux-gnu`，bundles `deb,rpm,appimage`。

这一步是 `cargo tauri build --target <triple> --bundles <list> --config <release 配置> --ci`。release 配置由 `resolve-config.mjs` 从 `src-tauri/tauri.release.conf.json` 模板加环境变量生成到 `target/release-tauri.conf.json`，强制 `build.beforeBuildCommand = ""`（UI 已单独构建）、`bundle.createUpdaterArtifacts = true` 并写入 `plugins.updater`。base 的 `src-tauri/tauri.conf.json` 不含 updater 配置，因此**普通本地 build 仍然不会把 app 变成联网的更新客户端**（运行时仍是 `NotProvisioned`）。

每平台的 `target/<triple>/release/bundle` 作为 `bundles-<platform>` artifact 上传（保留 30 天，`if-no-files-found: error`）。

### 4.1 发布资产（publish job 的 `dist/`）

publish job 下载全部 `bundles-*` 后：

1. `scripts/release/stage-updater.mjs --dir downloads --out dist` 把 updater 可安装的产物**扁平**拷进 `dist/`：AppImage、`*-setup.exe`（NSIS）、`*.msi`、`*.app.tar.gz`（连同 `.sig`）。它递归找产物，但 macOS 归档要从 `bundles-macos-aarch64` / `bundles-macos-x86_64` 目录名拿架构，并改名为 `<product>_<version>_<arch>.app.tar.gz`（bundler 原名没有架构）。
2. `scripts/update-manifest.mjs --dir dist ... --out dist/latest.json` 生成清单；每个平台 key 形如 `windows-x86_64-nsis`、`windows-aarch64-msi`、`darwin-aarch64-app`、`linux-x86_64-appimage`。清单只写 updater 可安装的键，`.sig` 来自同目录伴生文件，缺签名就拒绝生成。
3. 删除 `dist/latest.audit.json`（`update-manifest.mjs` 写出的审阅记录不是发布物，**不得上传**）。
4. 把非 updater 安装包（`.dmg`、`.deb`、`.rpm`）也拷进 `dist/`，附在同一个 Release 上（deb/rpm 用户由系统包管理器升级，这是 DESIGN.md 4.11 的既有分工；dmg 只是磁盘镜像，不在更新清单里）。同名冲突会直接失败。
5. `scripts/supply-chain/sbom.mjs --out dist/sbom.cdx.json` 生成 CycloneDX SBOM。
6. 在 `dist/` 里生成 `SHA256SUMS.txt`（除自身之外的所有文件，`LC_ALL=C sort`）。
7. `actions/attest-build-provenance` 对 `dist/*` 生成 build provenance attestation。
8. `gh release create <tag> <dist 下所有文件> --draft --verify-tag --generate-notes --title "git-desktop <tag>"`，版本号含 `-` 时加 `--prerelease`。

所以最终草稿 Release 的资产是：updater 归档与 `.sig`、`latest.json`、`sbom.cdx.json`、`SHA256SUMS.txt`、dmg/deb/rpm，以及 GitHub 的 attestation 记录（attestation 不进 release 资产列表）。

## 5. 签名模式与失败条件（一眼表）

- 缺 `UPDATER_PUBKEY` 或 `UPDATER_ENDPOINTS` → `resolve-config.mjs` exit 1，构建前就失败。
- 缺 `TAURI_SIGNING_PRIVATE_KEY` → Tauri CLI 签名失败（不会静默产出未签名的 updater 归档）。
- 没有 `WINDOWS_CERTIFICATE` → Windows 安装包不签名，只打 warning；有证书但没有 `WINDOWS_CERTIFICATE_PASSWORD` → workflow throw 失败。
- 没有 `APPLE_CERTIFICATE` → macOS 不签名（warning）；有 `APPLE_SIGNING_IDENTITY` 但没证书 → 失败；证书与口令只有其一 → 失败。
- `APPLE_ID` / `APPLE_PASSWORD` / `APPLE_TEAM_ID` 只配一部分 → 失败；三者都不配 → 跳过公证。
- 任何「缺一个签名」或清单生成失败都会让 job 失败，而不是发出一个有问题的 Release。
- 只配 Windows 证书不配 Apple 证书（或反过来）是允许的：两个平台独立。

## 6. 候选发布包复验（人工门槛，不能省）

workflow 只会创建**草稿**。在点 Publish 之前，必须对这次草稿的**候选资产**执行 `docs/manual-smoke-checklist.md` 的 **A 组全部 + B 组全部**：

> 跑不完不许发布：A 组有任一项未跑，发布说明里必须写明哪几行未经核对。

该清单是 DESIGN.md 第 3 节四条 `不可机器核对` 行的权威验收处；「CI 是绿的」在这四行上不构成任何证据。复验记录按清单 §4 的模板留档，并写进 Release notes（或链接到记录）。

草稿在发布前对普通用户不可见。注意 `gh release create` 对已存在的同名 Release 会失败，所以不要直接重跑一个已经建过草稿的 run：先删掉旧草稿（或删掉该 run 后重跑），详见 §7。

## 7. 发布与回滚

- **确认后发布**：在 GitHub Releases 页面打开该草稿，按 checklist §4 的模板补好发布说明，点 Publish。
- **草稿阶段回滚**：直接删除该草稿 Release（或删掉整个 workflow run），修好后重跑。`--verify-tag` 要求被推送的 tag 已存在；需要重打 tag 时，先删除旧 tag 再推送。
- **发布后发现有问题**：把 Release 撤回（删除或转为 draft）、或把 `latest.json` 从一个可切换的地址摘掉；已经下载的客户端不会自动回退，所以更可靠的修复是**发一个更高版本**。
  不要复用同一个 tag 重发不同字节的产物：客户端可能已经缓存或正在使用该版本的清单，重发同版本号的字节无法保证它被重新下载，应发一个更高的版本号。
- **密钥泄露**：立即轮换 `TAURI_SIGNING_PRIVATE_KEY` 并用新公钥重新发版。旧客户端的 `UPDATER_PUBKEY` 已编进二进制，它们只认旧公钥；轮换意味着旧客户端无法再接受新包，这是这条通道的固有限制。

## 8. 已验证 / 未验证（如实记录）

**本轮在本机验证过的**：

- `resolve-config.mjs --self-test`（endpoint 与 pubkey 校验）；
- `stage-updater.mjs --self-test`（macOS 改名、缺签名拒绝、忽略项、交给 `update-manifest` 的 8 个键）；
- `update-manifest.mjs` 用六平台夹具跑通（12 个平台键，覆盖 darwin/linux/windows 的 x86_64 与 aarch64），且 `--check` 能重新校验刚写出的清单；
- `scripts/ci/check-workflows.py` 与 PyYAML 解析 `.github/workflows/release.yml`；
- `core/src/domain/appupdate.rs` 的 `updater_target_for` 含 Windows ARM64（23 条单测全过）。

**没有验证、需要在真实 runner 上第一次跑时重点看的**：

- 整条 workflow 从未在 GitHub 托管 runner 上执行（本机没有 secrets，也没有 macOS/Linux runner）；
- `cargo tauri build` 的 release bundle 在本机因 MSVC 工具链的 `ring` 编译失败**没有产出过**安装包（审计 D4 的既有事实，环境问题）；因此安装包可用性、签名、macOS notarization、升级路径均**没有端到端证据**；
- runner 标签 `windows-11-arm`、`macos-15-intel`、`ubuntu-22.04-arm` 当前是否存在需要第一次试跑确认；
- Tauri bundler 的实际产物文件名是否都能被 `stage-updater` / `update-manifest` 的 arch 解析接受，也要第一次真实产物才能确认。

在这些跑通并留下候选包的 A+B 组复验记录之前，**不得把这次整改写成「已可上线」**。这是审计 D4 的原始结论，本轮不改变它。

## 9. 相关文档

- `docs/上线前功能审计报告.md`：D4（发布流水线）、D5（updater provision 二选一）、D6（许可）与第 8 节 DoD；
- `docs/manual-smoke-checklist.md`：A 组四条不可机器核对行与 B 组；
- `docs/license-audit.md`：根许可与第三方许可复核；
- `scripts/supply-chain/README.md`：SBOM、lock 源检查与 advisory baseline；「Shipping artifacts belong to release.yml」；
- `DESIGN.md` 4.11（「打包、分发与跨平台」）及其末尾的整改注记。
