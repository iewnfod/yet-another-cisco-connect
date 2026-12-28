# 发布流程

发布 Release 后，GitHub Actions 自动构建 Linux 安装包并上传到该 Release；全部构建成功后，再自动把 AUR 包 `yet-another-cisco-connect-bin` 推到 AUR。

## 三个 workflow

| 文件 | 触发 | 作用 |
|---|---|---|
| `.github/workflows/release.yml` | Release 发布；或手动在 tag 上运行 | 在 `ubuntu-22.04` 和 `ubuntu-22.04-arm` 上各构建一份，上传 `.deb`、`.rpm`、`.AppImage` 到 Release |
| `.github/workflows/aur-trigger.yml` | 上面的 Release 工作流运行结束 | Release 结论为 `success` 时，向下一个工作流发送 tag |
| `.github/workflows/aur.yml` | 收到上一步的 tag；或手动运行并填写 tag | 下载两个 `.deb`，渲染 `.aur/PKGBUILD`，推送到 AUR |

AUR 触发放在单独的 `workflow_run` 工作流里，而不是 Release 工作流内部：由 `release` 事件启动的运行没有触发其他工作流的权限，直接发送会得到 403。

## 一次性准备

1. 仓库改为 Public。AUR 用户安装时由 `makepkg` 匿名下载 Release 资产，私有仓库的资产无法下载。
2. 在 AUR 账户的「SSH 公钥」页登记一把公钥。首次推送会自动创建包，包会归属该账户。
3. 把对应的私钥加到仓库的 Actions secret，名称 `AUR_SSH_PRIVATE_KEY`。`lumina-terminal` 仓库使用的是同一个 secret 名，可以直接复用同一把密钥。

Release 工作流不需要其他 secret。应用没有自动更新功能，不需要 `TAURI_SIGNING_PRIVATE_KEY`。

## 发布步骤

1. 把下面三处的版本号改成同一个值，例如 `0.2.0`：
   - `package.json` 的 `version`
   - `src-tauri/Cargo.toml` 的 `version`
   - `src-tauri/tauri.conf.json` 的 `version`
2. 提交、打 tag、推送：

   ```sh
   git commit -am "chore: release v0.2.0"
   git tag v0.2.0
   git push origin master v0.2.0
   ```

3. 在 GitHub 上基于该 tag 创建 Release 并发布。可以直接发布，也可以先存为草稿、写好说明后再发布；`published` 事件在发布时触发。
4. 之后不需要操作。Release 页面的 Actions 列表里依次出现 Release → Trigger AUR publish → Publish to AUR 三个运行。

### 约束

- tag 格式必须是 `v<版本号>`，并且和 `tauri.conf.json` 的 `version` 一致。Release 工作流会先检查这一点，不一致直接失败。
- 不支持预发布 tag，例如 `v0.2.0-rc1`。AUR 的 `pkgver` 不允许包含 `-`。需要测试构建时，直接发一个正式版本。
- 不要在 Release 上勾选「Set as a pre-release」。`tauri-action` 更新 Release 时会把它改回正式版。

## 构建产物的链接方式

构建时 OpenSSL 和 libxml2 以静态库方式链入二进制，其余库动态链接：

- 构建机是 Ubuntu，`libssl` 的 soname 是 `libssl.so.3`，`libxml2` 是 `libxml2.so.2`。Arch 当前分别是 `libssl.so.4` 和 `libxml2.so.16`。动态链接的产物在 Arch 上无法启动，而 AUR 包只是把 `.deb` 里的文件重新打包。
- OpenSSL 通过 `cargo build --features bundled-openssl` 从源码构建（`src-tauri/Cargo.toml`）。本地构建不启用这个 feature，仍然使用系统库。
- 这份 OpenSSL 的 `OPENSSLDIR` 是构建机上的路径 `/usr/local/ssl`，在用户机器上不存在，默认找不到系统 CA。v0.1.0 的发布包因此连接任何网关都会报 `unable to get local issuer certificate`。现在应用在连接前通过 `set_ca_file` 显式加载系统 CA bundle（`src-tauri/src/vpn/ca.rs`）。配置了服务器证书指纹的配置不加 CA file：OpenConnect 加载 CA file 时不看它的 system-trust 开关，给了的话任何系统信任的证书都会通过验证而不再和指纹比对。
- 本地很难复现这个问题，有两层原因：本地构建链接的是系统 libssl（`OPENSSLDIR` 是 `/etc/ssl`）；即使启用 `bundled-openssl`，`cargo run` / `cargo test` 启动的进程也不是启动器环境，因为 cargo 会在自己进程里为 libgit2 设置 `SSL_CERT_FILE` 和 `SSL_CERT_DIR`，子进程会继承这两个变量。要验证，运行 `cargo test --features bundled-openssl -- --ignored --nocapture ca_file_makes`，它先清掉这两个变量，再对一个真实网关各做一次不设和设置 CA bundle 的 TLS 握手。
- libxml2 由 Release 工作流用 cmake 构建，版本号写在 `release.yml` 的 `LIBXML2_VERSION`，通过环境变量 `ANYCONNECT_LIBXML2_DIR` 交给 `anyconnect-sys`。
- 产物依赖的动态库是 `webkit2gtk-4.1`、`gtk3`、`dbus`、`zlib`，这些 soname 在 Ubuntu 和 Arch 上相同。AUR 包的 `depends` 与此对应。

Release 工作流最后一步会把 `.deb` 内二进制的 `NEEDED` 列表写进运行的 Summary 页面，并断言其中没有 `libssl`、`libcrypto`、`libxml2`。断言失败时 Release 结论为失败，AUR 不会被触发。

## 手动操作

重跑某个 tag 的 Release（例如上传失败后重试）：在 Actions 页面选择 Release 工作流，点「Run workflow」，在「Use workflow from」里选择该 tag。成功后会照常触发 AUR。

只重推 AUR（例如改了 `.aur/PKGBUILD`）：在 Actions 页面运行「Publish to AUR」，填入 tag。

改了 PKGBUILD 但版本号不变时，AUR 不会接受内容相同的提交。把 `aur.yml` 里 `PKGREL` 的值加一后再运行。

## 本地检查 PKGBUILD

`.aur/PKGBUILD` 是模板，`pkgver` 和校验和是占位符，不能直接交给 namcap 或 makepkg。先渲染再检查：

```sh
d=$(mktemp -d)
s=$(sha256sum /dev/null | cut -d' ' -f1)
PKGVER=0.0.0 PKGREL=1 SHA256_AMD64=$s SHA256_ARM64=$s \
  envsubst '${PKGVER} ${PKGREL} ${SHA256_AMD64} ${SHA256_ARM64}' < .aur/PKGBUILD > "$d/PKGBUILD"
namcap "$d/PKGBUILD"
(cd "$d" && makepkg --printsrcinfo)   # 可选：查看生成的 .SRCINFO
```

`namcap` 没有输出即通过。
