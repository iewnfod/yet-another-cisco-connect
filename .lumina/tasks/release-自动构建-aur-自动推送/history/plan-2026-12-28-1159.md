<!-- lumina: session=ses_d45450764ffeoHCUQ3ZCKa2t4f -->

# 目标

为 `yet-another-cisco-connect` 添加 GitHub Actions：发布 Release 时自动构建 Linux x86_64 / aarch64 两个 .deb，构建成功后自动推送 AUR 包 `yet-another-cisco-connect-bin`。触发链路照搬 `../lumina-terminal/.github`，按本仓库的依赖情况调整构建步骤。

# 与参考仓库的差异（决定了实现细节）

| 项目 | lumina-terminal | 本仓库 |
|---|---|---|
| 触发链路 | Release → pkg-trigger（workflow_run）→ aur（repository_dispatch） | 相同，但只有 AUR 一条腿，文件名用 `aur-trigger.yml` |
| 构建矩阵 | 5 个 target | `ubuntu-22.04` + `ubuntu-22.04-arm`，只有 Linux |
| updater 签名 | 有（`TAURI_SIGNING_PRIVATE_KEY`、`latest.json`） | 无。不传签名 key，tauri-action 只上传 bundle 产物 |
| 原生依赖 | 无 | `anyconnect-sys` 从源码静态编 OpenConnect 9.20，链接 OpenSSL 和 libxml2 |
| CI apt 依赖 | 见参考 | 额外需要 `libclang-dev`（bindgen）、`libssl-dev`、`zlib1g-dev` |

**soname 问题**：ubuntu-22.04 的 libssl-dev 是 3.0（soname `libssl.so.3`），libxml2 是 2.9（`libxml2.so.2`）；Arch 当前是 `libssl.so.4` / `libxml2.so.16`。动态链接的产物在 Arch 上无法启动。处理方式（已确认）：CI 上把两个库静态链进二进制。产物 NEEDED 只剩 `libz.so.1`、GTK/WebKit/GIO 系列、`libdbus-1.so.3`、`libgcc_s.so.1`、`libc.so.6`，这些 soname 在两端一致。

**tauri-cli 的 appindicator 检查**：tauri-cli 2.13.1 在 `tray-icon` feature 启用时，打包阶段用 pkg-config 找 appindicator 库，找不到直接 panic。本仓库用 `linux-ksni` 运行时不需要它，但 CI 仍要装 `libappindicator3-dev`。

**.deb 文件名**（tauri-cli 源码确认）：`{productName}_{version}_{arch}.deb` → `yet-another-cisco-connect_<ver>_amd64.deb` / `yet-another-cisco-connect_<ver>_arm64.deb`。

# 改动文件

## 1. `src-tauri/Cargo.toml`（改）

`[features]` 新增一项，本地构建行为不变：

```toml
# Statically links OpenSSL into the binary. The release workflow enables this
# so the .deb does not depend on the build host's libssl soname.
bundled-openssl = ["anyconnect/vendored-openssl"]
```

然后在 `src-tauri/` 下跑一次 `cargo metadata > /dev/null`，让 Cargo.lock 收录 `openssl-src` 及其依赖。确认 diff 只有新增条目。

## 2. `.github/workflows/release.yml`（新）

`on: release: published` + `workflow_dispatch`（后者用于在已有 tag 的 ref 上重跑）。matrix 两个 Linux target，`fail-fast: false`，`permissions: contents: write`。步骤：

1. checkout、pnpm（`version: latest`）、Node（`lts/*`，cache pnpm）、Rust stable + target
2. apt：`libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev xdg-utils libclang-dev libssl-dev zlib1g-dev`。不装 `libxml2-dev`，保证只用到下一步的静态库
3. **校验 tag 与版本一致**：`${tag#v}` 必须等于 `tauri.conf.json` 的 `version`，否则 `::error` 退出。aur.yml 用 tag 拼资产文件名，不一致会在下载阶段才失败，这里提前拦截
4. **构建静态 libxml2**：`git clone --depth 1 --branch v2.15.4 https://github.com/GNOME/libxml2.git`，cmake `-DBUILD_SHARED_LIBS=OFF -DLIBXML2_WITH_PROGRAMS=OFF -DLIBXML2_WITH_TESTS=OFF -DLIBXML2_WITH_ICONV=OFF -DLIBXML2_WITH_MODULES=OFF -DCMAKE_INSTALL_LIBDIR=lib`，install 到 `$RUNNER_TEMP/libxml2-static`，写 `ANYCONNECT_LIBXML2_DIR` 到 `$GITHUB_ENV`
5. `pnpm install --frozen-lockfile`
6. 读取已有 release 的 title/body（照搬参考，保留手写 release note）
7. `tauri-apps/tauri-action@v1`，`args: "--target <target> --features bundled-openssl"`，不传 `TAURI_SIGNING_PRIVATE_KEY`
8. **检查产物链接**：从 .deb 取出 `usr/bin/yet-another-cisco-connect`，`readelf -d | grep NEEDED` 写入 `$GITHUB_STEP_SUMMARY`；若 NEEDED 含 `libssl`/`libcrypto`/`libxml2` 则 `::error` 失败。Release 结论为 failure 时 `aur-trigger` 不会触发，坏包不会进 AUR

## 3. `.github/workflows/aur-trigger.yml`（新）

`on: workflow_run: workflows: ["Release"], types: [completed]`。`if: conclusion == 'success'`，单 job，`permissions: contents: write`。`head_branch` 为空或 `master` 时报错退出（对应在 master 上手动跑 Release 的情况），否则 `gh api POST /dispatches -f event_type=publish-aur -f client_payload[tag]=<tag>`。沿用参考仓库的原因：release 事件触发的 run 调 dispatch 端点会 403，`workflow_run` 有正常权限。

## 4. `.github/workflows/aur.yml`（新）

照搬参考，替换包名和资产名：
- `on: workflow_dispatch(tag 必填)` + `repository_dispatch: publish-aur`
- `concurrency: aur-publish, cancel-in-progress: false`
- 解析 tag → `pkgver`；`gh release download` 两个 .deb 并算 sha256
- `envsubst` 渲染 `.aur/PKGBUILD`（只替换 `${PKGVER} ${PKGREL} ${SHA256_AMD64} ${SHA256_ARM64}`），`bash -n` + 残留占位符扫描
- SSH 配置（`AUR_SSH_PRIVATE_KEY`）、clone 或 init `ssh://aur@aur.archlinux.org/yet-another-cisco-connect-bin.git`（包尚不存在，首次走 init 分支，首次 push 自动创建）
- `apt-get install pacman-package-manager` → `makepkg --printsrcinfo`
- 有变更才 commit + push

## 5. `.aur/PKGBUILD`（新，模板）

- `pkgname=yet-another-cisco-connect-bin`，`pkgver=${PKGVER}`，`pkgrel=${PKGREL}`
- `pkgdesc="Multi-profile Cisco Secure Client (AnyConnect) client with a local SOCKS5 proxy"`
- `arch=('x86_64' 'aarch64')`，`url="https://github.com/iewnfod/yet-another-cisco-connect"`，`license=('MPL-2.0')`
- `depends=('webkit2gtk-4.1' 'gtk3' 'dbus' 'hicolor-icon-theme')`。不列 `openssl`/`libxml2`，因为已静态链入
- `optdepends=('1password-cli: read credentials from 1Password')`
- `provides`/`conflicts` 用 `${pkgname%-bin}`
- `source_x86_64` / `source_aarch64` 指向 release 下载地址，`sha256sums_*` 用占位符；`noextract` 阻止 makepkg 自动解包
- `package()`：`bsdtar -xOf "$deb" 'data.tar.*' | bsdtar -xf -`，`cp -a` 到 `$pkgdir`（与参考一致）
- `Maintainer: Iewnfod <iewnfoddd@outlook.com>`

## 6. `docs/RELEASE.md`（新）+ `README.md`（改一行）

文档内容：所需 secret（`AUR_SSH_PRIVATE_KEY`）、发布步骤（三处版本号同步 → tag → push → 创建 Release → 自动构建 → 自动推 AUR）、tag 与版本必须一致、手动重推 AUR 的方式（`aur.yml` workflow_dispatch 传 tag）、首次推送需要 AUR 账户已登记公钥。README「开发」一节加一行链接。

# 本地验证

- `cargo metadata` 后 `git diff src-tauri/Cargo.lock` 只新增 openssl-src 相关条目
- `cargo check --features bundled-openssl`（`src-tauri/`）：确认 feature 链路 `bundled-openssl → anyconnect/vendored-openssl → anyconnect-sys/vendored-openssl → openssl-sys/vendored` 可解析且 build script 能跑。会下载并编译 OpenSSL 源码，预计 3–5 分钟
- 三个 workflow 用 PyYAML 解析，确认语法合法
- 渲染 PKGBUILD 到临时目录后：`bash -n`、`makepkg --printsrcinfo`、`namcap PKGBUILD`

# 只能在首次 CI 运行时验证的点

- ubuntu-22.04 上静态 libxml2 + `anyconnect-sys` 的 configure/链接是否通过
- 产物的实际 NEEDED 列表（步骤 8 会断言并写入 job summary）
- aarch64 runner 上的同一流程

# 需要你手动完成（不在本次改动内）

1. 仓库改为 PUBLIC（首次发布前）
2. AUR 账户「SSH 公钥」页登记公钥；私钥加到本仓库 secret `AUR_SSH_PRIVATE_KEY`（可与 lumina-terminal 共用同一把）
3. 发布前同步 `package.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json` 三处版本号

# 不做的事

- 不加 Tauri updater / `latest.json`
- 不改 `tauri.conf.json`
- 不动 `.lumina/`、`.opencode/` 的 git 跟踪状态（参考仓库把它们放进了 .gitignore，本仓库当前有 tracked 文件，不在本次范围）
- 不新建 LICENSE 文件
