# Yet Another Cisco Connect

多配置的 Cisco Secure Client 客户端，基于 Tauri 2、React 19 和 Rust。

应用以普通用户进程运行，连接网关后在本地提供一个 SOCKS5 代理（TCP `CONNECT` 与 UDP `ASSOCIATE`）。不创建 TUN 设备，不修改系统路由和 DNS，可以和官方客户端或其他 VPN 同时运行。

设计与调研见 `docs/`：

- `docs/research.md`：技术调研、验证记录和已知陷阱
- `docs/design/`：界面设计稿

## 环境要求

| 项目 | 要求 |
|---|---|
| 操作系统 | Linux。`macOS` 未经验证，`Windows` 不受支持 |
| 凭证 | 每次连接时输入，或安装 1Password CLI 后引用 1Password 条目 |
| 构建 | Rust 1.90 以上、Node.js 与 pnpm、C 编译器、`make`、`pkg-config`、zlib、OpenSSL 头文件、libxml2、libclang |

## 构建

```sh
pnpm install
pnpm tauri dev      # 开发模式
pnpm tauri build    # 发布构建
```

`src-tauri/.cargo/config.toml` 把并行编译进程数限制为 2。Tauri 依赖树完整编译时，默认按 CPU 核数并行的 `rustc` 进程可能占满内存。内存充裕的机器可以调高该值。

## 使用

1. 点击“新建配置”，填写名称和网关地址，例如 `vpn2fa.hku.hk`。
2. 需要自动填充时填写 1Password 引用，格式为 `op://vault/item/field`。“验证”按钮检查引用能否读取，不显示内容。
3. 打开配置，点击“连接”。网关要求输入的字段会显示在卡片里。
4. 连接成功后，卡片上显示 SOCKS5 地址，默认 `127.0.0.1:1080`。
5. 代理默认不要求认证，本机任何程序都能使用。需要限制时，在“设置”的“访问认证”里填用户名和密码，之后客户端必须提供它们。

Clash（mihomo）中的节点配置：

```yaml
proxies:
  - name: company-vpn
    type: socks5
    server: 127.0.0.1
    port: 1080
    udp: true
    # 仅在应用里设置了访问认证时填写
    # username: alice
    # password: s3cret
```

访问认证的密码会原样保存在配置文件里，因为它每次启动代理都要用到。它保护的是对本机代理的访问，和 VPN 账号的密码无关。

### 每个配置可设置的内容

| 字段 | 说明 |
|---|---|
| 连接地址 | 网关主机名，可带端口和路径。不带协议时按 `https` 处理 |
| 名称、副标题 | 卡片上显示的文字 |
| 用户名 | 可选。填写后认证表单不再询问 |
| 密码的 1Password 引用 | 可选。留空则每次连接时输入。密码不会保存到磁盘 |
| 一次性密码的 1Password 引用 | 可选。第二因素表单出现时读取 |
| 认证组 | 可选。网关提供多个认证组时预先选定 |
| 服务器证书指纹 | 可选。自签名证书填写 `pin-sha256:…`、`sha256:…` 或 `sha1:…` |
| 主题色 | 卡片内按钮的颜色 |
| 卡片背景色 | 卡片的颜色。卡片上的文字颜色按亮度自动取深色或白色 |
| Logo、背景图 | 图片会复制到应用数据目录，配置中只保存文件名 |

### 配置文件

位于 `$XDG_DATA_HOME/com.iewnfod.yacc/config.toml`，由 `tauri-plugin-store` 写入，可以手工编辑。

```toml
[app.settings]
accentColor = "#1A73E8"
socks5Host = "127.0.0.1"
socks5Port = 1080
# 可选。两项必须同时设置。
socks5User = "alice"
socks5Password = "s3cret"

[[app.profile]]
gateway = "vpn2fa.hku.hk"
id = "…"
themeColor = "#8EC63F"
title = "香港大學"
```

## 1Password

应用调用系统安装的 `op` CLI 读取凭证，不包含 SDK。

- `op` 需要按 1Password 文档设置组权限，并在桌面应用中开启“与 1Password CLI 集成”。
- 读取凭证时 1Password 桌面应用可能弹出系统认证提示。这是 1Password 的授权模型决定的。
- 配置里只保存 secret reference。密码只在内存中传给认证回调。

“设置”页显示 `op` 的安装状态。

## 已知限制

| 限制 | 说明 |
|---|---|
| 日志内容 | 界面日志来自连接流程的各个步骤和网关返回的表单文字。`anyconnect` 封装层没有暴露 OpenConnect 的进度输出，连接失败时只能显示操作名和状态码 |
| 重连后的地址变化 | 隧道重连后如果网关重新分配了地址，协议栈不会更新，需要手动重连 |
| 单连接 | 同一时间只保持一个连接 |
| SSO 回跳端口 | 网关启用浏览器 SSO 时使用端口 29786，与官方客户端相同。两者同时运行会冲突 |
| CSD / HostScan | 不支持 |
| IPv6 | 协议栈只处理 IPv4 |
| HTTP 代理 | 未实现 |
| 代理访问认证 | 支持用户名和密码（RFC 1929）。密码以明文保存在配置文件中 |
| 1Password 的无终端调用 | 应用从桌面启动器启动时没有控制终端。调研记录引用的社区报告称部分桌面环境会因此拒绝 `op` 连接桌面应用，GNOME 下未复现。本应用未做专项验证 |

## 开发

```sh
cargo test                       # src-tauri
cargo clippy --all-targets -- -D warnings
pnpm build
```

代码结构：

| 路径 | 内容 |
|---|---|
| `src-tauri/src/vpn/` | 连接流程、认证表单与界面之间的桥接 |
| `src-tauri/src/stack/` | 基于 smoltcp 的用户态协议栈，接在 socketpair 的一端 |
| `src-tauri/src/proxy/` | SOCKS5 服务端 |
| `src-tauri/src/config.rs` | 配置模型与 TOML 存储 |
| `src-tauri/src/onepassword.rs` | `op` CLI 封装 |
| `src/i18n/` | 简体中文和英文词典 |
| `src/state/` | Context Provider |

界面文字由前端翻译。后端事件只携带消息键和参数，两个词典的键由类型检查保持一致。

直接用 `cargo build` 得到的二进制默认连接开发服务器。要加载已打包的前端，需要启用 `custom-protocol` feature：

```sh
pnpm build
cargo build --manifest-path src-tauri/Cargo.toml --features custom-protocol
```
