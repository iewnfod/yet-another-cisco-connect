<!-- lumina: session=ses_d45450764ffeoHCUQ3ZCKa2t4f -->

# 完成报告：Release 自动构建 + AUR 自动推送

## 改动

| 文件 | 状态 | 内容 |
|---|---|---|
| `src-tauri/Cargo.toml` | 改 +4 | `[features]` 新增 `bundled-openssl = ["anyconnect/vendored-openssl"]`，仅 CI 通过 `--features` 启用 |
| `src-tauri/Cargo.lock` | 改 +10 | 新增 `openssl-src 400.1.0+4.1.0` 及 `openssl-sys` 对它的引用，无其他变化 |
| `.github/workflows/release.yml` | 新 | `release: published` / `workflow_dispatch`。`ubuntu-22.04` + `ubuntu-22.04-arm`。步骤：apt 依赖 → 校验 tag 与 `tauri.conf.json` 版本一致 → cmake 构建静态 libxml2 2.15.4 并写入 `ANYCONNECT_LIBXML2_DIR` → tauri-action 构建上传（`--features bundled-openssl`，不传签名 key）→ 从 .deb 取出二进制，`readelf -d` 写入 Summary，并断言 NEEDED 中没有 `libssl`/`libcrypto`/`libxml2` |
| `.github/workflows/aur-trigger.yml` | 新 | `workflow_run` 监听 Release 结束，结论为 `success` 时 `repository_dispatch` 事件 `publish-aur`，`client_payload.tag` 取 `head_branch` |
| `.github/workflows/aur.yml` | 新 | 解析 tag 并拒绝含 `-` 的 pkgver → `gh release download` 两个 .deb 算 sha256 → `envsubst` 渲染 → `bash -n` + 残留占位符扫描 → SSH 配置 → clone 或 init AUR 仓库 → `makepkg --printsrcinfo` → 有变更才 commit + push |
| `.aur/PKGBUILD` | 新 | 模板。`pkgname=yet-another-cisco-connect-bin`，`arch=(x86_64 aarch64)`，`license=(MPL-2.0)`，`depends=(webkit2gtk-4.1 gtk3 dbus zlib hicolor-icon-theme)`，`optdepends=(1password-cli)` |
| `docs/RELEASE.md` | 新 | 三个 workflow 的作用、一次性准备、发布步骤、约束、静态链接说明、手动重推、本地检查 PKGBUILD 的命令 |
| `README.md` | 改 +3 | `docs/` 列表和「开发」一节各加一行指向 `docs/RELEASE.md` |

## 验证

| 项目 | 命令 | 结果 |
|---|---|---|
| feature 链路 + 静态链接 | 独立 `CARGO_TARGET_DIR` 下，按 workflow 同样的 cmake 参数构建静态 libxml2 2.15.4，`ANYCONNECT_LIBXML2_DIR=<prefix> cargo build --features bundled-openssl -j 6`（debug） | 链接成功，无 undefined reference。产物 NEEDED 为 `libz.so.1`、GTK/WebKit/GIO 系列、`libdbus-1.so.3`、`libgcc_s.so.1`、`libm.so.6`、`libc.so.6`，不含 `libssl`/`libcrypto`/`libxml2` |
| Cargo.lock 更新 | `cargo metadata` | 只新增 10 行 |
| workflow 语法 | PyYAML 解析三个文件 | 通过 |
| workflow 规则 | actionlint 1.7.12（runner 标签、表达式语法） | rc=0。负面测试：改错 runner 标签可被报出 |
| tauri-action 输入名 | 与 `tauri-apps/tauri-action@v1` 的 `action.yml` 比对 | `tagName` `releaseName` `releaseBody` `releaseDraft` `prerelease` `args` 全部存在 |
| PKGBUILD | 按 aur.yml 的方式渲染 → `bash -n` → `makepkg --printsrcinfo` → `namcap` | 全部通过，namcap 无输出，.SRCINFO 的 arch/depends/source 字段正确 |
| 文档命令 | `docs/RELEASE.md`「本地检查 PKGBUILD」代码块原样执行 | 通过 |

## 执行中的两处修正

- 第一次 `cargo metadata` 失败，报 `openssl-src ^400.0.1` 找不到匹配版本。原因是本地走 rsproxy 镜像且 sparse 索引缓存未刷新；刷新后拿到 `400.1.0+4.1.0`。CI 直接用 crates.io，不受影响。
- 参考仓库注释里的本地检查方式 `namcap .aur/PKGBUILD` 对模板不可用（`${PKGVER}` 不是合法版本号，namcap 直接报错）。本仓库的文档和模板注释改为先渲染再 namcap，命令已验证。

## 还需在首次 CI 运行时验证

- ubuntu-22.04 与 ubuntu-22.04-arm 上的完整构建。本地验证在 Arch 上以 debug profile 完成；release profile 开了 LTO，native 静态库不参与 LTO，预期无差异，但未实际跑。
- AUR 包尚不存在，首次推送走 `git init` 分支。参考仓库同一逻辑已在 `lumina-terminal-bin` 上验证过。
- tauri-cli 在 `tray-icon` feature 下要求 pkg-config 能找到 appindicator 库，否则打包阶段 panic。workflow 已装 `libappindicator3-dev`；本地 Arch 机器上该库存在，未能复现「缺失时失败」的情况。

## 需要你手动完成

1. 仓库改为 Public（当前 PRIVATE，AUR 用户的 `makepkg` 无法匿名下载资产）。
2. AUR 账户登记 SSH 公钥；私钥加到仓库 secret `AUR_SSH_PRIVATE_KEY`（可与 `lumina-terminal` 共用）。
3. 首次发版前同步 `package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json` 三处版本号，tag 用 `v<版本号>`，不要用 pre-release tag。

## 未改动

- `tauri.conf.json`、updater 相关配置、LICENSE 文件。
- `.lumina/`、`.opencode/` 的 git 跟踪状态。本次 `.lumina/tasks/` 下新增了 harness 生成的任务文件，是否提交由你决定。
- 本地验证用的 4.6G 临时 target 目录已清理，未触碰项目的 `src-tauri/target/`。
