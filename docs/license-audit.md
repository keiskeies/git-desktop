# 第三方许可与根许可文件复核（工程复核，需法务确认）

日期：2026-12-23  
范围：仓库根许可文件、第三方依赖许可清单、分发文本缺口  
性质：**本文是工程复核，不是法律意见，也未经法务审核。** 文中「待法务复核」「需法务确认」均表示尚未获得法律结论。

## 1. 结论摘要

- 根目录新增 `LICENSE`（双许可指引）、`LICENSE-MIT`、`LICENSE-APACHE`（Apache 2.0 官方原文 11358 字节），与 `Cargo.toml` workspace.package 的 `license = "MIT OR Apache-2.0"` 与 README `## License` 段一致；2026 年版权年份取自仓库现有元数据与 git 历史（见 §3）。
- 新增 `NOTICE`：项目版权、双许可、两份生成清单的计数与保留声明要点、需随分发保留的第三方文本位置。
- 将 8 份关键第三方许可原文**逐字节**复制到 `docs/license-*.txt`（哈希与源文件一致，见 §6），覆盖 libgit2（GPL-2.0 + linking exception、WinHTTP 的 GPL/LGPL）、MPL-2.0、Apache-2.0 WITH LLVM-exception、CDLA-Permissive-2.0。
- 清单本身仍是 `node scripts/licenses.mjs` 的生成产物，**本次未改生成脚本、CI**；仅在供应链整改改写 `ui/package-lock.json` 的 registry host 后按流程重跑了生成器（两份清单的 `sources`/`contentHash` 与 node `source` 字段随之更新，条目与分类计数不变，见 §2 表下注）。`node scripts/licenses.mjs --check` 为通过（§7）。
- 尚有 2 个 `unknown`、1 个 MPL crate 缺本地许可正文、libgit2/WinHTTP 的链接例外适用性、r-efi 选支等待法务复核（§5）。**不得把本复核写成「已合规」或已经获得法律通过结论**。

## 2. 范围、依据与输入

| 输入 | 值 / 位置 |
| --- | --- |
| 许可声明 | `Cargo.toml:9` `license = "MIT OR Apache-2.0"`；`Cargo.toml:10` `authors = ["git-desktop contributors"]` |
| README | `README.md:392-395`（MIT 或 Apache-2.0，二者择一） |
| 打包版权 | `src-tauri/tauri.conf.json:43` `copyright: Copyright (c) 2026 git-desktop contributors` |
| Rust 清单 | `ui/src/data/third-party-rust.json`，642 条（`sources.cargoLockPackages`） |
| Node 清单 | `ui/src/data/third-party-node.json`，85 条（`sources.packageLockIncluded`） |
| lock 文件 | `Cargo.lock` sha256 `3f04d60082cc4fb50bd72676dc1996fce31d9d61b886aaa4d794cc3a1ce0fc2a` |
| | `ui/package-lock.json` sha256 `20e15ce5cf7b830f0faf981e586d83a21c00e7ca0fbcc1d56315e0e2b9a4c03e` |
| 清单 contentHash | rust `2587a292a7479bb3a453d2d755000e8d29052577f01af07ded19862d989fef60`；node `f3cf0ad2d8283ed40007d5711ea9a5a0c1b78c5935c86e50d8ba31cfad886898` |
| 生成/校验 | `node scripts/licenses.mjs`（生成）；`node scripts/licenses.mjs --check`（逐字节比对） |

注意：复核期间供应链整改（task-7）把 `ui/package-lock.json` 中 235 个 resolved host 统一为 `registry.npmjs.org`（原 `registry.npmmirror.com`）；已按流程重跑 `node scripts/licenses.mjs`，本次上表记为更新后的 lock 与两份清单 contentHash。除 node 条目的 `source` 字段（85 条）与 sources/contentHash 外，条目内容（版本、checksum、spdx、category、licenseFiles 等）与重生成前一致；清单条目数不变。

复核方式：读生成器 `scripts/licenses.mjs`、清单 JSON 与 `$CARGO_HOME` 下已解包的 crate 源（本机 `~/.cargo/registry/src/rsproxy.cn-e3de039b2554c837/`）、`Cargo.lock` 依赖关系、以及 `ui/src/lib/thirdParty.ts` / `ui/src/components/settings/ThirdPartyNotices.tsx`。未做法务判断、未运行全量测试。

## 3. 版权年份与主体

- `git log` 只有 3 个 commit，均为 2026-12-22，唯一作者 `keiskeies <right_way@foxmail.com>`；历史中无单独 Copyright 行。
- 现有仓库元数据已给出版权主体写法：`Cargo.toml:10` 的 `git-desktop contributors`、`src-tauri/tauri.conf.json:43` 的 `Copyright (c) 2026 git-desktop contributors`。新增的根许可文件使用同一行，未杜撰公司名或额外年份。
- 著作权人身份（个人/组织、是否需要把 git 作者真实身份列为权利人）需由权利方/法务在发布前确认；本复核不改变现有声明。
- 仓库内未发现 ttf/woff/otf 等字体文件，故 NOTICE 不列字体许可；UI 中的 `FONT_ASSET_NOTE`（`ui/src/lib/thirdParty.ts:467-469`）只是文案键，不代表仓库带字体资产。

## 4. 清单统计（以本次生成结果为准）

### 4.1 Rust

642 条 = 639 个第三方 + 3 个本仓库 workspace crate（`git-desktop-app`、`git-desktop-bench`、`git-core`，`licenses.note.self`，MIT OR Apache-2.0）。

| category | 条数 | 含义/代表 |
| --- | ---: | --- |
| permissive | 624（其中 3 条 self，第三方 621） | MIT、Apache-2.0、BSD、ISC、Unicode-3.0 等 |
| permissive-with-exception | 7 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| file-level-copyleft | 6 | MPL-2.0 |
| copyleft-with-linking-exception | 1 | `libgit2-sys@0.18.8+1.9.7` |
| copyleft-option | 2 | `r-efi@5.3.0`、`r-efi@6.0.0` |
| unknown | 2 | `target-lexicon@0.13.5`、`webpki-root-certs@1.0.12` |

noteKeys 分布：vendored 456；无 note 171；readException+vendored 7；self 3；copyleftOption 2；linkingException+vendored 1；unknown 1（webpki-root-certs）；unknown+vendored 1（target-lexicon）。`licenseFiles` 非空的 589 条。

高频 SPDX：`MIT OR Apache-2.0` 384；`MIT` 135；`MIT OR Apache-2.0 OR Zlib` 26；`Unlicense OR MIT` 18；`Unicode-3.0` 18；`Apache-2.0` 7；`(Apache-2.0 WITH LLVM-exception) OR Apache-2.0 OR MIT` 7；`MPL-2.0` 6；`ISC` 5；`BSD-3-Clause` 4；`BSL-1.0` 3；`Zlib` 3。

### 4.2 Node

85 条全部 `category: permissive`，unknown 0。`shipsWithRuntime=true` 82 条：MIT 79、`MIT OR Apache-2.0` 2（`@tauri-apps/api@2.13.0`、`@tauri-apps/plugin-dialog@2.9.0`）、`BSD-3-Clause` 1（`highlight.js@11.13.0`）。仅 dev 的 3 条（`devOptional=true`）：`@types/prop-types@15.7.15`（MIT）、`@types/react@18.3.32`（MIT）、`typescript@5.6.3`（Apache-2.0）。

**85 条 Node 的 `licenseFiles` 全部为空**：清单记录了 SPDX 与 lock 版本，但本机没有任何 Node 包的本地 LICENSE 文件可复制；其许可正文需从发布包/官方仓库取得，不能在现状下宣称「已随产品提供全文」。

## 5. 逐项复核（重点）

### 5.1 MPL-2.0：6 个 file-level-copyleft crate

| crate | licenseFiles | vendored | 备注 |
| --- | --- | ---: | --- |
| cssparser 0.38.0 | LICENSE | 1 | |
| cssparser-macros 0.7.1 | LICENSE | 1 | |
| dtoa-short 0.3.5 | LICENSE | 1 | |
| option-ext 0.2.0 | LICENSE.txt | 1 | |
| selectors 0.41.0 | （空） | 0 | licenseDeclared MPL-2.0，但本地 crate 包没有 LICENSE 文件；**需分发前补许可全文并复核** |
| uluru 3.1.0 | LICENSE | 1 | |

义务要点（MPL-2.0 原文见 `docs/license-mpl-2.0.txt`，取自 cssparser 0.38.0 的 LICENSE，sha256 `fab3dd6bdab226f1c08630b1dd917e11fcb4ec5e1e020e2c16f83a0a13863e85`）：保留许可与版权/专利/免责声明声明（3.4）、分发 Covered Software 时提供源码（3.1）、可执行形式分发时告知如何取得源码（3.2）、修改 MPL 覆盖文件时该文件源码需按 MPL 公开。是否接受 MPL 的文件级义务以及 selectors 缺正文的处置，**需法务确认**。

`selectors 0.41.0` 的 crate 目录经查无 LICENSE/COPYING 等文件（仅 Cargo.toml/README/源码），`licenseFiles: []`、`noteKeys: []`。不能写成「有随包全文」。它的源码文件头未见 MPL 声明文本（15 个 .rs 文件未出现 `Mozilla Public License` 字样），因此也不能从包内拼出正文。补全文时可从 MPL 2.0 官方文本取得，但分发前须法务核对其有效性。

### 5.2 `libgit2-sys 0.18.8+1.9.7`（vendored libgit2，GPL-2.0-only + libgit2 linking exception）

- 来源：`Cargo.toml:21` 把 `git2` 设为 `default-features = false, features = ["vendored-libgit2"]`，因此随二进制编译/携带 vendored libgit2 源码。
- manifest：`spdx` = `MIT OR Apache-2.0 AND GPL-2.0-only WITH LicenseRef-libgit2-linking-exception`；category `copyleft-with-linking-exception`；noteKeys `licenses.note.linkingException` + `licenses.note.vendored`；`licenseDeclared` 仅 `MIT OR Apache-2.0`（这是 crate 自身声明，不含 vendored 部分）。
- `licenseFiles`: LICENSE-APACHE、LICENSE-MIT（crate 自身双许可）；`vendoredLicences` 4 项：
  1. `LICENSE-APACHE` — Apache-2.0（无 exception）
  2. `libgit2/COPYING` — GPL-2.0-only WITH LicenseRef-libgit2-linking-exception，72970 字符，sha256 `e0938121c0554985fe17196ac38fc590d149268e9c46e0c0e7a2eae1354fae71`；文件头是 libgit2 版权声明和 LINKING EXCEPTION 大字，随后才是 GPL 正文，末尾附 bundle 的 ZLib、ISC、PCRE2、winhttp LGPL、SHA1、wildmatch、OpenSSL、ntlmclient、llhttp、RSA MD4 等声明。
  3. `libgit2/deps/winhttp/COPYING.GPL` — GPL-2.0-only WITH 同一 exception，51023 字符，sha256 `d9a8038088df84fde493fa33a0f1e537252eeb9642122aa4b862690197152813`
  4. `libgit2/deps/winhttp/COPYING.LGPL` — LGPL-2.1-only，26530 字符，sha256 `dc626520dcd53a22f727af3ee42c770e56c97a64fe3adb063799d8ab032fe551`
- 上述原文已逐字节复制：`docs/license-libgit2-gpl2-with-exception.txt`、`docs/license-winhttp-gpl-2.0-with-exception.txt`、`docs/license-winhttp-lgpl-2.1.txt`、`docs/license-libgit2-sys-LICENSE-APACHE.txt`、`docs/license-libgit2-sys-LICENSE-MIT.txt`。
- **需法务确认**：(a) 该 linking exception 的表述是否覆盖 git-desktop 静态链接 libgit2 后整体分发；(b) 随 vendored 源码可能被编译的 WinHTTP 定义文件在 Windows 构建中是否实际进入产物，以及 LGPL-2.1 的源码/可替换性/通知义务如何满足；(c) 分发时必须原样保留 libgit2/COPYING 内的所有 bundled notices。
- 生成器对 libgit2-sys 有显式守卫（`scripts/licenses.mjs` 约 598-604 行：category 非预期会 throw），防止该 crate 被误判为普通 permissive；分类不会静默降级。

### 5.3 r-efi：copyleft-option 2 条

`r-efi@5.3.0`、`r-efi@6.0.0`：`spdx/licensesDeclared` 均为 `MIT OR Apache-2.0 OR LGPL-2.1-or-later`，`licenseFiles: []`，`vendoredLicences` 空，noteKeys `licenses.note.copyleftOption`。

- 三选一许可，**实际依赖哪一支尚未在构建产物或文档中声明**。不能写成「已选 MIT」。需法务确认后（例如以仓库声明或构建文档固化选支）再记录。
- `Cargo.lock` 中 `getrandom 0.3.4` / `getrandom 0.4.3` 引用 r-efi，但其 Cargo.toml 的条件是 `target_os = "uefi"` 且 `getrandom_backend = "efi_rng"`（UEFI 目标专用）。**当前 Windows/常见桌面构建的 fingerprint 目录未见 r-efi 条目**，它们只是被 Cargo.lock 收录的 target 相关依赖；但清单按 lock 收录，仍需在复核中说明其为本机未编译的 lock 条目。该条件依赖细节是工程观察，不能替代法务对可选许可的结论。

### 5.4 permissive-with-exception 7 条（Apache-2.0 WITH LLVM-exception）

`linux-raw-sys@0.12.1`、`linux-raw-sys@0.4.15`、`rustix@0.38.44`、`rustix@1.1.6`、`wasi@0.11.1+wasi-snapshot-preview1`、`wasip2@1.0.4+wasi-0.2.12`、`wit-bindgen@0.57.1`。

- SPDX 均为 `(Apache-2.0 WITH LLVM-exception) OR Apache-2.0 OR MIT`，noteKeys `licenses.note.readException` + `licenses.note.vendored`。
- 每条的 vendored 文件中都有 `LICENSE-Apache-2.0_WITH_LLVM-exception`，其 sha256 全部为 `268872b9816f90fd8e85db5a28d33f8150ebb8dd016653fb39ef1f94f2686bc5`（12243 字节，与 `target-lexicon 0.13.5` 的 LICENSE 字节相同）。已复制到 `docs/license-apache-2.0-with-llvm-exception.txt`。
- 次要观察：清单里这些 vendored 文件的 `exception` 字段为 false（生成器的签名表只识别组合表达，未单独识别 `Apache-2.0 WITH LLVM-exception`），但 crates 的 SPDX 组合表达式本身已正确保留 exception。这是分类显示细节，**本次未改生成器**（清单仅因 lock 的 registry host 更新而由生成器重写，exception 字段未变）；是否需要在清单中更精确呈现，建议后续复核。

### 5.5 unknown 2 条（根因已定位，仍待法务复核）

1. `target-lexicon@0.13.5` — `Cargo.toml` 的 `license = "Apache-2.0 WITH LLVM-exception"`；repository `https://github.com/bytecodealliance/target-lexicon`；`licenseFiles: ["LICENSE"]`、vendored 1 个 LICENSE 被识别为 Apache-2.0、exception=false；manifest `spdx: unknown`、category `unknown`、noteKeys `unknown`+`vendored`。
   - **根因**：`scripts/licenses.mjs` 的 `LICENSE_MAP` 没有单独的 `Apache-2.0 WITH LLVM-exception` 精确项（只有组合 `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT`）。
   - 其 LICENSE 与 §5.4 的 LLVM-exception 文本字节一致（sha256 `268872...`），已复制到 `docs/license-apache-2.0-with-llvm-exception.txt`。
   - 依赖路径：`Cargo.lock` 中 `cfg-expr 0.20.11` → `target-lexicon`；`system-deps 7.0.8/9.0.1` → `cfg-expr`，`system-deps` 是 gtk-sys 等 Linux 系统库 crate 的 build-dependency；本机 Windows fingerprint 未见 cfg-expr/target-lexicon，即属 Linux 构建路径上的构建期依赖。
2. `webpki-root-certs@1.0.12` — `Cargo.toml` 的 `license = "CDLA-Permissive-2.0"`；repository `https://github.com/rustls/webpki-roots`；`licenseFiles: ["LICENSE"]`，vendored 0；manifest `spdx: unknown`、category `unknown`、noteKeys `unknown`。
   - **根因**：`LICENSE_MAP` 没有 `CDLA-Permissive-2.0` 项。本地 LICENSE（2371 字节）以 `# Community Data License Agreement - Permissive - Version 2.0` 开头；已复制到 `docs/license-cdla-permissive-2.0.txt`（sha256 `e271993808fec50ab29350b39539cdec611a9103f827e0aa26d61da70e2d33f8`）。README 说明它由 Mozilla root certs（CCADB 数据）派生。
   - 依赖路径：`rustls-platform-verifier 0.7.1` → `webpki-root-certs`（其 Cargo.toml 中 wasm32 目标依赖；另有 dev-dependency）。当前 Windows release fingerprint 有 `rustls-platform-verifier`，未见 `webpki-root-certs` 指纹；`reqwest` 的 rustls 特性引用它。

**两条 unknown 都没有在本次改成 permissive，也没有被移出清单**：`ui/src/lib/__tests__/thirdParty.test.ts:237-244` 明确断言 Rust unknownView 非空、Node unknownView 为空，若改清单为 permissive 会破坏测试并把待复核项静默隐藏。它们必须在发布前由法务逐条判定并决定是否补齐生成器映射（若改映射需同步重生成清单并过测试）。

## 6. 本次新增文件与来源哈希

| 文件 | 来源 | bytes | sha256 |
| --- | --- | ---: | --- |
| `LICENSE` | 自写双许可指引 | 663 | `141783e7e5bf074e54e8eac3778bfc69dc7d64df1c41301f62e3b0ae77e6f62a` |
| `LICENSE-MIT` | 标准 MIT 文本，版权行 2026 git-desktop contributors | 1081 | `a15959e95ea00e98f34c3d28428c58c1803ec13f9bb5fb77658784d68f20ce01` |
| `LICENSE-APACHE` | https://www.apache.org/licenses/LICENSE-2.0.txt 原文（未改写） | 11358 | `cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30` |
| `NOTICE` | 自写汇总 | — | 以文件为准 |
| `docs/license-libgit2-gpl2-with-exception.txt` | libgit2-sys 0.18.8+1.9.7 / libgit2/COPYING | 72970 | `e0938121c0554985fe17196ac38fc590d149268e9c46e0c0e7a2eae1354fae71` |
| `docs/license-winhttp-gpl-2.0-with-exception.txt` | libgit2-sys ... / libgit2/deps/winhttp/COPYING.GPL | 51023 | `d9a8038088df84fde493fa33a0f1e537252eeb9642122aa4b862690197152813` |
| `docs/license-winhttp-lgpl-2.1.txt` | ... / libgit2/deps/winhttp/COPYING.LGPL | 26530 | `dc626520dcd53a22f727af3ee42c770e56c97a64fe3adb063799d8ab032fe551` |
| `docs/license-mpl-2.0.txt` | cssparser 0.38.0 / LICENSE | 16726 | `fab3dd6bdab226f1c08630b1dd917e11fcb4ec5e1e020e2c16f83a0a13863e85` |
| `docs/license-apache-2.0-with-llvm-exception.txt` | target-lexicon 0.13.5 / LICENSE（与 linux-raw-sys 等同名文件字节一致） | 12243 | `268872b9816f90fd8e85db5a28d33f8150ebb8dd016653fb39ef1f94f2686bc5` |
| `docs/license-cdla-permissive-2.0.txt` | webpki-root-certs 1.0.12 / LICENSE | 2371 | `e271993808fec50ab29350b39539cdec611a9103f827e0aa26d61da70e2d33f8` |
| `docs/license-libgit2-sys-LICENSE-MIT.txt` | libgit2-sys / LICENSE-MIT | 1057 | `378f5840b258e2779c39418f3f2d7b2ba96f1c7917dd6be0713f88305dbda397` |
| `docs/license-libgit2-sys-LICENSE-APACHE.txt` | libgit2-sys / LICENSE-APACHE | 10847 | `a60eea817514531668d7e00765731449fe14d059d3249e0bc93b36de45f759f2` |

复制方式：以 UTF-8 读入原文后写出，未 trim、未改行尾、未加注释；写出后 sha256 与源文件一致。文本首字符的空格等版式原样保留（如 libgit2/COPYING 以空格缩进开头）。

## 7. 自动门禁现状（`scripts/licenses.mjs --check`）

- 重生成后执行 `node scripts/licenses.mjs --check`：exit 0，两个清单 `check ok`。生成器只读 `Cargo.lock`、`ui/package-lock.json`、`$CARGO_HOME` 的 crate 源与 `ui/src/data/*`，无网络。
- 重新生成前（旧 lock，host=registry.npmmirror.com）与重新生成后（新 lock，host=registry.npmjs.org）各跑过一次 `--check`，均 exit 0。重新生成只改变 node 条目 85 条的 `source` 字段（逐条核对：85 处差异全是 source），以及 `sources.packageLock` 与两个 `contentHash`；Rust 条目与统计完全一致。
- `--check`（`scripts/licenses.mjs:784-798`）**只逐字节比较两份清单 JSON**，不检查根 `LICENSE`、`NOTICE`、`docs/license-*.txt` 是否存在，也不检查 `unknown` 数量、是否新增 copyleft。
- CI 的 `license-gate`（`.github/workflows/ci.yml:367-379`）先 `cargo fetch --locked` 再跑 `node scripts/licenses.mjs --check`。它依赖 `$CARGO_HOME` 有已解包的 crate 源；空 registry 会让生成器 throw（注释 356-362 已说明），而不是静默通过。
- 本次**未改** `scripts/licenses.mjs`、`.github/workflows/ci.yml`、`Cargo.toml`、README、DESIGN 或其他 agent 的范围；`ui/src/data/third-party-*.json` 只由生成器在 lock 更新后重写（见上）。

### 建议（未实施，供 lead 排期）

1. 在 license gate 或单独的检查中增加根 `LICENSE`、`LICENSE-MIT`、`LICENSE-APACHE`、`NOTICE` 及 `docs/license-*.txt` 存在性与非空检查，并为第三方文本副本保留哈希清单。
2. 为 `unknown` 建显式 allowlist/人工复核清单（记录法务结论与到期日），并让 gate 在出现新的 unknown 或新的 copyleft 类别时失败；当前 unknown 已见测试依赖，不能直接删除。
3. 依赖更新流程：lock 变更后必须重跑 `node scripts/licenses.mjs` 并提交两个 JSON；`--check` 的 STALE 已是 gate。可加「生成器自身与清单同轮变更」的审查提示。
4. 生成器补充 `Apache-2.0 WITH LLVM-exception`、`CDLA-Permissive-2.0` 的精确映射（并修正 vendored exception 标记），重生成后需更新本复核和测试；这属于后续改动，本次未做。
5. 与 SBOM/发布流程（task-7 供应链方向）衔接：同一份 lock 生成的 SBOM 应与这两份清单一致，发布物需附第三方 notices 包。

## 8. 分发缺口（发布前必须处理，待法与发布流程确认）

- **打包未携带这些文本**：`src-tauri/tauri.conf.json` 的 `bundle`（30-79 行）没有 `resources`（或 `extraResources`）字段，因此当前 Tauri 安装包不会自动带上根 `LICENSE*`、`NOTICE` 或 `docs/license-*.txt`。需由发布流程把 §6 的文本（至少根许可、NOTICE、全部第三方许可/声明）加入安装包/发布附件，并在产品内可访问。发布包仍需按各许可要求保留版权声明和许可全文。
- **UI 只显示标识，不显示全文**：`ui/src/lib/thirdParty.ts` 的清单字段只有 spdx/licenseDeclared/licenseFiles/vendoredLicences 等（没有 licenseText/licenseBody/fullText 字段）；`ui/src/components/settings/ThirdPartyNotices.tsx` 渲染包名、SPDX、note keys 和文件提示，**没有许可全文页面**。因此不能对外称「应用内已提供全部许可全文」。
- **Node 包没有本地许可文件**：85 条 `licenseFiles` 全空；需从 npm 包内的 LICENSE 或官方仓库取得全文并把它们纳入 notices 包。
- **源码分发**：若以源码形式分发，registry crate 源由 Cargo 在构建时拉取；随仓库只带 `Cargo.lock` 与清单，不包含所有 crate 的源码/LICENSE。源码包发布时需附相应版权声明/许可文本（尤其 MPL 的 Covered Software、libgit2 的 COPYING）。
- 其他：CHANGELOG/README 未改，许可名称在文档中的引用保持原样。

## 9. 待法务复核清单（汇总）

| # | 事项 | 现状 |
| --- | --- | --- |
| 1 | 2 个 unknown：`target-lexicon 0.13.5`（Apache-2.0 WITH LLVM-exception）、`webpki-root-certs 1.0.12`（CDLA-Permissive-2.0） | 根因是生成器映射缺失；文本已复制；须法务确认是否可接受 |
| 2 | MPL-2.0 6 crate 的文件级义务接受度；`selectors 0.41.0` 无本地 LICENSE 正文 | 5 个有本地文本，1 个待补全文 |
| 3 | `libgit2-sys` 的 GPL-2.0-only + libgit2 linking exception 是否覆盖 git-desktop 的静态链接；WinHTTP LGPL-2.1 的处理 | 文本已复制，需法律分析 |
| 4 | `r-efi` 的 MIT OR Apache-2.0 OR LGPL-2.1-or-later 三选一如何固定/说明 | 未在仓库固化选支 |
| 5 | LLVM-exception 组合（7 条）与 target-lexicon 的 exception 表述 | 文本已备，当前清单 spdx 已保留组合 |
| 6 | 版权主体与年份（`git-desktop contributors`、2026），以及 `src-tauri/tauri.conf.json:43` 的版权行 | 与 Cargo.toml 一致，主体仍需权利方确认 |
| 7 | 发布物附带的许可文本范围与位置（安装包、UI、发布附件） | 当前 bundle 未含，UI 无全文 |
| 8 | 生成器 unknown / copyleft gate 的内部流程 | 本次未改；建议见 §7 |

## 10. 局限与未做

- 未获得法务意见；本文所有结论均为工程事实陈述与待复核清单。
- 未改生成器/CI/`Cargo.toml`/README/DESIGN/`ui`；未运行全量测试（未改测试范围）。清单 JSON 仅随 lock 更新由生成器重写（见 §2、§7）。
- 未验证实际发布二进制的内容（未构建安装包）；「bundle 未含文本」依据 `src-tauri/tauri.conf.json` 的静态配置。
- 未核验所有 642 个 crate 的逐文件许可声明，只按生成器分类与重点条目抽检；生成器本身不做全文合规审查。
- 未检查每个第三方包是否带有额外 NOTICE 文件（生成器只列 licenseFiles/vendoredLicences 中出现的路径）；发布前需在 notices 包中逐包保留真实 LICENSE/NOTICE。
