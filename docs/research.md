# 调研记录：anyconnect-rs、代理模式与 1Password 集成

| 项目 | 内容 |
|---|---|
| 调研日期 | 2026-12-26 |
| 项目 | yet-another-cisco-connect（Tauri 2 + React 19 + TypeScript） |
| 调研环境 | CachyOS，GNOME + Wayland，rustc 1.96，cargo 1.96 |
| 系统组件 | openconnect 9.21，1Password 桌面版 8.12.50，未安装 `op` CLI，polkit 在运行 |
| 文档状态 | 调研完成。UI 设计在后续会话中进行，本文档不含 UI 设计 |

本文档供后续会话直接使用。每条结论都标注了验证状态：**已验证**（在本机执行过）、**文档确认**（来自官方文档或源码）、**待验证**。

## 0. 已定决策

| 决策 | 内容 | 日期 |
|---|---|---|
| 协议层 | 使用 `anyconnect` crate（networks-rs/anyconnect-rs） | 2026-12-26 |
| 工作模式 | 只做代理模式：对外提供 SOCKS5（主）和 HTTP（可选）代理 | 2026-12-26 |
| 不做的事 | 不做 TUN 模式，不做特权 helper | 2026-12-26 |
| 凭证来源 | 1Password，通过官方 `op` CLI 子进程读取 | 2026-12-26 |
| 待定 | 协议栈基座、监听端口、是否启用 HTTP 代理和访问认证 | 见第 9 节 |

## 1. 结论总表

| 主题 | 结论 | 状态 |
|---|---|---|
| anyconnect-rs 可用性 | 本机从 crates.io 编译并运行通过。它只负责认证和隧道数据收发 | 已验证 |
| 代理模式数据通路 | `SOCK_DGRAM` socketpair 代替 TUN fd，用户态协议栈接另一端，双向通路成立 | 已验证（不含真实网关） |
| 非特权创建 TUN | `TUNSETIFF` 返回 EPERM，需要 `CAP_NET_ADMIN` | 已验证 |
| 代理模式的特权需求 | 不需要特权，不修改系统路由和 DNS | 已验证（数据通路层面） |
| 1Password 访问路径 | 调用系统安装的官方 `op` CLI。没有 Rust SDK | 文档确认 |
| 1Password 交互 | 会话过期后需要一次系统认证提示，做不到零交互 | 文档确认 |
| `op` 在 GUI 进程中的行为 | 无 PTY 时部分桌面环境会拒绝连接。本机未实测 | 待验证 |
| 与 Clash 对接 | mihomo 用 `type: socks5` 节点；UDP 需要我们实现 UDP ASSOCIATE | 文档确认 |

## 2. 目标形态：代理模式

### 2.1 数据通路

```mermaid
flowchart LR
  subgraph clients["使用方"]
    APP["Clash / 浏览器 / 其他应用"]
  end
  subgraph proc["本应用（普通用户进程）"]
    PROXY["SOCKS5 / HTTP 服务端"]
    STACK["用户态 TCP/IP 栈<br/>持有 VPN 分配的地址"]
    OC["anyconnect-rs<br/>OpenConnect 9.20"]
    OPS["op 子进程"]
    UI["Tauri 界面"]
    PROXY -->|"TCP connect / UDP"| STACK
    STACK <-->|"IP 包，保留报文边界"| PAIR["socketpair<br/>AF_UNIX SOCK_DGRAM"]
    PAIR <-->|"read / write"| OC
    UI --> OPS
    UI --> OC
  end
  APP -->|"127.0.0.1:端口"| PROXY
  OC <-->|"CSTP / DTLS"| GW["Cisco 网关"]
  OPS <-->|"Unix socket"| APP1P["1Password 桌面应用"]
```

socketpair 两端的分工，与 OpenConnect 上游的 script-tun 模式一致：

| socketpair 端 | 持有者 | OpenConnect 的操作 | 含义 |
|---|---|---|---|
| A | `Client::setup_tun_fd` | `read(tun_fd)` | 协议栈发往远端网络的出站包 |
| A | 同上 | `write(tun_fd)` | 远端网络到达的入站包 |
| B | 协议栈的 `Device` | `recv` | 取走入站包，交给协议栈 |
| B | 同上 | `send` | 把协议栈产生的出站包放入 |

### 2.2 与 TUN 模式的差别

- 只有配置了代理的应用走 VPN。分流由 Clash 的规则决定。
- 不修改系统路由表和 DNS。可以和官方客户端或其他 VPN 同时运行。
- 进程以普通用户运行。不需要 pkexec、systemd 服务或 setcap。
- 代价：需要自己处理 DNS、MTU、IPv6 和重连后的地址变化，见 2.5。

### 2.3 验证记录

| # | 验证内容 | 做法 | 结果 |
|---|---|---|---|
| V1 | 普通用户创建 TUN | 打开 `/dev/net/tun`（0666）后执行 `TUNSETIFF` | 失败，EPERM |
| V2 | 私有命名空间内创建 TUN | `unshare -Urn`，然后 `ip tuntap add`、配地址、加默认路由 | 通过。宿主的接口和路由表没有变化 |
| V3 | `setup_tun_fd` 接受 socketpair | `client.setup_tun_fd(end_a)` | 返回成功，`interface_name()` 为 `None` |
| V4 | 协议栈主动连接 | smoltcp 发起 TCP connect，测试进程在 A 端读取 | 收到单个 IP 包，`10.9.0.2:40000 -> 10.9.0.1:443`，SYN 标志置位 |
| V5 | 握手 | 测试进程写入 SYN-ACK | 栈内 socket 进入 ESTABLISHED，A 端读到最后的 ACK |
| V6 | 应用数据 | 栈内 `send_slice` | A 端读到的载荷与写入内容一致 |
| V7 | 反向 UDP | 测试进程写入 UDP 包 | 栈内 UDP socket 收到，源地址正确 |
| V8 | 关闭连接 | 测试进程写入 FIN | 栈内确认 FIN，接收方向关闭 |

V3 到 V8 由一个不依赖 VPN 网关的程序完成。测试进程在 A 端扮演隧道对端。程序名 `pairprobe`，位置见附录 A。

**未验证**：OpenConnect 主循环在这个 fd 上的真实读写、DTLS 数据、吞吐、tokio 异步桥接。这些需要测试网关。

### 2.4 上游依据

以下均来自 `anyconnect-sys` 0.1.2 内 vendored 的 OpenConnect 9.20 源码（文档确认）。

- `openconnect_setup_tun_script`（`tun.c`）创建 `socketpair(AF_UNIX, SOCK_DGRAM, 0, fds)`，再把 `fds[0]` 交给 `openconnect_setup_tun_fd`。上游自己就有用 socketpair 充当 TUN 的用法。
- `openconnect_setup_tun_fd`（`tun.c:441`）只做四件事：设置 close-on-exec、保存 fd、设置非阻塞、注册到监听集合。在启用 vhost 的构建里还会尝试 vhost，见 2.5。
- `os_read_tun` 的注释写明 TUN fd 只需要是 "non-blocking reads on a select()able file descriptor"。读取用 `read(vpninfo->tun_fd, buf, len)`，一次读取必须得到一个完整报文。
- `os_write_tun` 用 `write(vpninfo->tun_fd, data, len)`。
- 主循环用 `select()` 监听 TUN fd。
- 数据路径上没有对 TUN fd 的 ioctl。

### 2.5 实现要点与已知陷阱

| 事项 | 内容 | 来源 |
|---|---|---|
| socketpair 类型 | 必须用 `SOCK_DGRAM`。`SOCK_STREAM` 会丢失报文边界，`os_read_tun` 一次读取就得不到完整包 | 源码 |
| 非阻塞 | A 端由 `setup_tun_fd` 设置。**B 端必须自己设置**，否则协议栈调用 `receive()` 时阻塞在 `recv` 上 | 探测中遇到 |
| 读缓冲 | 不小于 MTU。OpenConnect 的 `pkt->len` 决定单次 `read` 的长度 | 源码 |
| vhost 日志 | 构建启用了 `HAVE_VHOST`。`setup_tun_fd` 会尝试 vhost，失败后回退，多出两条日志。功能不受影响。实现时过滤这两条日志 | 已验证 |
| vhost 的两条日志 | `Detected virtual address range ...` 和 `Failed to set vring #0 RX backend: ...`。没有 `/dev/vhost-net` 权限的用户看到的是 `Failed to open /dev/vhost-net` | 已验证，源码 |
| 主循环阻塞 | `run_mainloop` 是阻塞调用，放到专用线程，用 `CommandHandle` 发送 Cancel、Pause、Detach、Statistics | README |
| 认证回调 | `authentication_handler` 是同步回调，在回调里同步执行 `op` 可行 | 源码 |
| DNS | 收到域名请求时，通过栈内 UDP 向 VPN 的 DNS 服务器查询。服务器列表取 `network_config().dns`，另有 `split_dns` 和 `domain` | 设计 |
| MTU | 取 `network_config().mtu`，设置到协议栈 | 设计 |
| IPv6 | 网关分配 `address_v6` 时才需要处理，否则丢弃 | 设计 |
| 重连 | `reconnecting_handler` 之后地址可能变化，存量连接需要处理 | 设计 |
| split 路由 | 进入代理的流量全部走 VPN。`split_includes` 和 `split_excludes` 在代理模式下不自动生效，分流交给 Clash | 设计 |
| 监听地址 | 默认 `127.0.0.1` | 设计 |
| SSO | 网关启用 SAML SSO 时，OpenConnect 在 `[::1]:29786` 监听浏览器回跳，等待 `GET /api/sso/<token>`。端口固定，与官方客户端相同，同时运行会冲突。此场景应用不调用 `op` | 源码 |

### 2.6 探测程序的关键代码

以下代码在本机编译并运行通过。smoltcp 版本 0.14.0。

创建 socketpair：

```rust
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

fn socketpair() -> (OwnedFd, OwnedFd) {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` is a valid two-element array.
    let rc = unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, fds.as_mut_ptr()) };
    assert_eq!(rc, 0);
    // SAFETY: both fds are open on success.
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
}
```

smoltcp 的 `Device` 适配：

```rust
use smoltcp::phy::{Device, DeviceCapabilities, RxToken, TxToken};
use smoltcp::time::Instant;
use std::os::unix::net::UnixDatagram;

struct PairDevice {
    sock: UnixDatagram, // non-blocking
    caps: DeviceCapabilities,
}

struct RxTokenOwned(Vec<u8>);

impl RxToken for RxTokenOwned {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

struct TxTokenOwned(UnixDatagram);

impl TxToken for TxTokenOwned {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        // One send() per packet keeps the boundary on OpenConnect's side.
        self.0.send(&buf).expect("send towards OpenConnect side");
        r
    }
}

impl Device for PairDevice {
    type RxToken<'a> = RxTokenOwned;
    type TxToken<'a> = TxTokenOwned;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let mut buf = vec![0u8; 4096];
        match self.sock.recv(&mut buf) {
            Ok(n) => {
                buf.truncate(n);
                Some((RxTokenOwned(buf), TxTokenOwned(self.sock.try_clone().ok()?)))
            }
            Err(_) => None,
        }
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        self.sock.try_clone().ok().map(TxTokenOwned)
    }

    fn capabilities(&self) -> DeviceCapabilities {
        self.caps.clone()
    }
}
```

接入 OpenConnect 和发起连接：

```rust
let (end_a, end_b) = socketpair();
client.setup_tun_fd(end_a)?; // anyconnect::Client

let stack_side = UnixDatagram::from(end_b);
stack_side.set_nonblocking(true)?; // required, see 2.5

let mut caps = DeviceCapabilities::default();
caps.medium = smoltcp::phy::Medium::Ip;
caps.max_transmission_unit = 1400;
let mut device = PairDevice { sock: stack_side, caps };

let mut iface = Interface::new(Config::new(HardwareAddress::Ip), &mut device, Instant::from_millis(0));
iface.update_ip_addrs(|addrs| {
    addrs.push(IpCidr::new(IpAddress::v4(10, 9, 0, 2), 24)).ok();
});
iface.routes_mut().add_default_ipv4_route(core::net::Ipv4Addr::new(10, 9, 0, 1))?;

let mut sockets = SocketSet::new(vec![]);
let tcp_handle = sockets.add(tcp::Socket::new(
    tcp::SocketBuffer::new(vec![0; 65536]),
    tcp::SocketBuffer::new(vec![0; 65536]),
));
let udp_handle = sockets.add(udp::Socket::new(
    PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 32], vec![0; 16384]),
    PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 32], vec![0; 16384]),
));

// Active connect from inside the stack.
sockets.get_mut::<tcp::Socket>(tcp_handle)
    .connect(iface.context(), (IpAddress::v4(10, 9, 0, 1), 443), 40000u16)?;
iface.poll(now, &mut device, &mut sockets); // returns PollResult
```

探测中使用的依赖声明：

```toml
anyconnect = { version = "=0.1.2", default-features = false, features = ["static"] }
smoltcp = { version = "0.14", default-features = false, features = ["std", "medium-ip", "proto-ipv4", "socket-tcp", "socket-udp"] }
libc = "0.2"
```

关闭 `rust-dns` 可以避免引入 hickory 和 tokio 依赖。

smoltcp 0.14 中与旧版本不同的签名（探测中逐个对照源码确认）：

| 项目 | 0.14 的签名 |
|---|---|
| `Config::new` | 参数是 `HardwareAddress`，IP 设备传 `HardwareAddress::Ip` |
| `Interface::poll` | 返回 `PollResult::{None, SocketStateChanged}`，不是 `Option` |
| `Instant::from_millis` | 参数 `T: Into<i64>` |
| `tcp::SocketBuffer` | 位于 `smoltcp::socket::tcp`，是 `RingBuffer<u8>` 的别名 |
| `add_default_ipv4_route` | 参数是 `core::net::Ipv4Addr` |
| `RxToken::consume` | `consume(self, f: FnOnce(&[u8]) -> R) -> R` |
| `TxToken::consume` | `consume(self, len: usize, f: FnOnce(&mut [u8]) -> R) -> R` |
| waker | TCP 和 UDP socket 都有 `register_recv_waker` 和 `register_send_waker`，可对接 tokio |

### 2.7 备选方案（未采用）：用户命名空间加内核协议栈

做法：子进程执行 `unshare` 进入用户和网络命名空间，在其中拥有 `CAP_NET_ADMIN`，用内核协议栈驱动 TUN，再通过 socketpair 与主进程的 OpenConnect 交换报文。TCP、UDP、ICMP、IPv6 都由内核处理，不需要用户态协议栈。

限制：

- 仅 Linux。
- 依赖非特权用户命名空间可用。本机 `kernel.unprivileged_userns_clone=1`，没有 AppArmor 限制。Ubuntu 24.04 有 AppArmor 限制，Flatpak 沙箱内可能被禁用。
- 需要管理子进程和跨命名空间的报文搬运。

V2 验证了可行性。因为只做代理模式且需要跨平台，首版不采用。

同类先例：wireproxy。用户态 WireGuard 加 gVisor netstack，对外提供 SOCKS5 和 HTTP，不创建内核 TUN，不需要 root。它的 SOCKS5 只支持 CONNECT，不支持 UDP。

## 3. 协议层：anyconnect-rs

### 3.1 基本情况

| 项目 | 内容 |
|---|---|
| crates.io 包名 | `anyconnect`（安全封装层）、`anyconnect-sys`（FFI 和源码构建） |
| 最新版本 | 0.1.2，2026-12-07。此前 0.1.0（2026-07-29）、0.1.1（2026-07-30） |
| 固定的 OpenConnect | 9.20，commit `8ae87c089bac597d9e09902bbedd03e0c45d8269` |
| 许可证 | `anyconnect`：MIT OR Apache-2.0。`anyconnect-sys`：LGPL-2.1-only |
| MSRV | 1.85，edition 2024 |
| 仓库 | github.com/networks-rs/anyconnect-rs，2026-07-22 创建，最后提交 2026-12-07 |
| 活跃度 | 13 次提交，1 位作者，0 star / fork / issue / PR / tag / release，没有 CI 工作流 |
| crates.io 下载量 | `anyconnect` 108，`anyconnect-sys` 190 |

默认 features 是 `static` 和 `rust-dns`。其他 features：`vendored-openssl`、`vendored-libxml2`、`rediect-tun-dns`（名称中的拼写是上游原样）。

### 3.2 能力边界

提供：

- 认证表单回调 `authentication_handler`。支持认证组选择、banner、message、error。
- 连接流程：`obtain_cookie`、`make_cstp_connection`、`setup_tun_*`、`setup_dtls`、`run_mainloop`。
- 三种 TUN 接入：`setup_tun_device(vpnc_script, interface)`、`setup_tun_script`、`setup_tun_fd(OwnedFd)`。本项目只用 `setup_tun_fd`。
- SSO：`external_browser_handler`。
- CSD：`setup_csd(wrapper, uid)` 和 `set_csd_environ`。
- 证书：客户端证书、多证书、证书 pin、自定义校验回调。
- 内置 TOTP 和 HOTP 生成。
- `network_config()` 返回地址、DNS、域、split 路由。

不提供：

- TUN 设备创建、IP/路由/DNS 配置、提权。本项目不需要。
- CSD wrapper 脚本本身和 HostScan 流程。
- 界面、配置存储、重连策略。

构建时禁用的能力：GnuTLS、libproxy、PKCS#11、PC/SC、GSSAPI、LZ4、外部 software token 库。

### 3.3 API 速查

构建器方法：`url`、`protocol`、`certificate_validator`、`server_certificate_hash`、`authentication_handler`、`config_handler`、`external_browser_handler`、`protect_socket_handler`、`statistics_handler`、`setup_tun_handler`、`reconnecting_handler`、`reconnected_handler`、`token_storage_handlers`、`dns_resolver`、`dns_resolver_backend`。

`Client` 的常用方法：

| 类别 | 方法 |
|---|---|
| 连接目标 | `set_url`、`set_protocol`、`set_hostname`、`set_url_path`、`set_sni`、`set_auth_group`、`set_http_proxy` |
| 凭证 | `set_cookie`、`cookie`、`set_client_certificate`、`set_key_password`、`set_token_mode` |
| TLS | `set_ca_file`、`set_system_trust`、`peer_certificate_hash`、`check_peer_certificate_hash` |
| SSO | `set_external_auth_allowed` |
| CSD | `setup_csd`、`set_csd_environ` |
| 流程 | `obtain_cookie`、`make_cstp_connection`、`setup_tun_fd`、`setup_dtls`、`run_mainloop` |
| 状态 | `network_config`、`interface_name`、`idle_timeout`、`authentication_expiration`、`cstp_cipher`、`dtls_cipher` |
| 控制 | `command_handle` |
| 日志 | `set_log_level` |

认证表单类型：

- `FormOptionKind`：`Text`、`Password`、`Select`、`Hidden`、`Token`、`SsoToken`、`SsoUser`、`Unknown(i32)`。
- `AuthFormResult`：`Submit`、`Cancelled`、`NewGroup`、`Error`。
- `AuthForm` 方法：`banner`、`message`、`error`、`options`、`is_challenge`、`has_second_auth`、`has_active_second_auth`、`auth_group_choices`、`set_auth_group_selection`、`set_auth_group`。
- `FormOption` 方法：`kind`、`name`、`label`、`value`、`is_ignored`、`is_second_auth`、`is_numeric`、`set_value`、`choices`、`set_choice`。

`NetworkConfig` 字段：`address`、`netmask`、`address_v6`、`netmask_v6`、`dns`、`nbns`、`domain`、`proxy_pac`、`gateway`、`mtu`、`split_dns`、`split_includes`、`split_excludes`、`cstp_options`、`dtls_options`。

`Command`：`Cancel`、`Pause`、`Detach`、`Statistics`。

### 3.4 本机编译验证

- 新建工程，依赖 `anyconnect = "=0.1.2"`，调用 `version()`、`supported_protocols()`、`build_capabilities()`。
- 编译通过，两个 crate 没有警告。
- 输出 `v9.20`、7 个协议后端（anyconnect、nc、gp、pulse、f5、fortinet、array）、`BuildCapabilities { flags: 0, oath: BuiltIn }`。
- 构建依赖：C 编译器、make、pkg-config、zlib、OpenSSL 头文件、libxml2、libclang（bindgen 使用）。
- 本机 OpenSSL 4.1.1 被 openssl-sys 0.9.119 接受。
- 二进制运行时动态链接 `libssl.so.4`、`libcrypto.so.4`、`libxml2.so.16`、`libz.so.1`。

### 3.5 风险

| 风险 | 说明 | 处理方向 |
|---|---|---|
| 项目成熟度 | 单人维护，没有 issue 跟踪和 CI | 安全封装层约 2900 行，许可证允许 fork |
| 固定在 9.20 | 9.21 修复了 #851：`buf_append()` 在输出恰好填满缓冲区时无限循环。已知触发路径是 `openconnect_setup_tun_device → prepare_script_env`，代理模式不经过 | 关注上游更新。必要时 fork 并合入一行修复 `buf_ensure_space(buf, ret + 1)`，或用 `ANYCONNECT_SOURCE_DIR` 指向打补丁的源码树 |
| 9.21 的其他修复 | base32 token secret 没有 `=` 填充时无法识别（#771）；TPM2 认证对话框收到空口令时崩溃（#842） | 本项目不使用内置 token 和 TPM，暂不处理 |
| 许可证 | 默认静态链接 LGPL-2.1-only 的 OpenConnect | 分发时提供源码以满足 LGPL 要求 |
| 运行时依赖 | 动态链接系统 OpenSSL 4 和 libxml2 | 分发到 OpenSSL 3.x 的发行版需要启用 `vendored-openssl` |
| 测试范围 | E2E 只覆盖本地假服务器上的表单、TOTP/HOTP、证书 pin、多证书。SSO、CSD、真实 TUN 没有测试 | 对真实网关的互通需要自己验证 |
| Windows | 只支持 `x86_64-pc-windows-gnu` 和 `aarch64-pc-windows-gnullvm`，不支持 MSVC。上游验证在 Wine 中完成 | 作为后续目标单独评估 |
| 企业网关要求 CSD/HostScan | API 已暴露，wrapper 脚本要自己携带。系统 openconnect 的脚本在 `/usr/lib/openconnect/csd-wrapper.sh`，可作为参考 | 取决于目标网关，待确认 |

## 4. 协议栈与代理服务端选型

### 4.1 用户态协议栈

代理场景需要协议栈**主动**向远端发起连接。部分库只支持相反方向，选型时先确认这一点。

| crate | 版本 | 许可证 | MSRV | 下载量 | 主动连接 | 判断 |
|---|---|---|---|---|---|---|
| `smoltcp` | 0.14.0 | 0BSD | 1.91 | 13,352,997 | 支持，`tcp::Socket::connect` | 建议作为基座。2.6 的探测用的就是它 |
| `netstack-smoltcp` | 0.2.5 | MIT OR Apache-2.0 | 1.91 | 293,544 | 不支持。`TcpStream` 只有 `local_addr` 和 `remote_addr`，实例只能由 `TcpListener::accept()` 得到 | 给 tun2socks 类工具使用，方向相反 |
| `ipstack` | 1.1.1 | Apache-2.0 | 未声明 | 153,255 | README 示例只有 `accept()` | 同上。仓库 narrowlink/ipstack |
| `tcpip` | 0.2.0 | MIT | 1.88 | 1,103 | 有 `TcpStream` 和 `Connect` | API 形态合适。2026-11-28 发布，仓库 kirklin/tcpip，尚无社区验证 |

`gvisor-netstack` 在 crates.io 上查不到。用 smoltcp 需要自己写 `Device` 适配和异步桥接。

### 4.2 代理服务端

| 用途 | 候选 | 版本 | 许可证 | 下载量 |
|---|---|---|---|---|
| SOCKS5 服务端 | `fast-socks5` | 1.0.0 | MIT | 2,965,822 |
| SOCKS5 | `tokio-socks` | 0.5.3 | 未核对 | 28,823,766 |

HTTP 代理的 CONNECT 隧道和明文转发逻辑简单，可以基于 `hyper` 自行实现。两者均未在本机编译验证。

### 4.3 其他相关 crate（仅记录版本）

| crate | 最新版本 | 说明 |
|---|---|---|
| `tauri` | crates.io 最新为 3.0.0-alpha.7 | 本项目使用 Tauri 2，选插件时要选 2.x 线 |
| `tauri-plugin-keyring` | 0.1.0 | |
| `keyring` | 5.0.0-alpha.1 | 稳定版为 3.x 或 4.x |
| `zbus` | 6.9.0 | D-Bus |
| `nix` | 0.32.0 | 可用于 `openpty` |

## 5. 与 Clash 对接

mihomo 的 SOCKS5 上游节点配置（文档确认，来源 MetaCubeX/Meta-Docs）：

```yaml
proxies:
  - name: company-vpn
    type: socks5
    server: 127.0.0.1
    port: 1080
    # username: ...
    # password: ...
    udp: true
```

| 字段 | 说明 |
|---|---|
| `type` | `socks5`。HTTP 代理节点用 `type: http` |
| `udp` | 默认 `false`。开启后 mihomo 通过 UDP ASSOCIATE 转发 UDP |
| `tls` | 可选。上游需要 TLS 包装时开启 |
| `ip-version` | `server` 是域名时控制解析的地址族。本应用监听 `127.0.0.1`，用不到 |

对本应用的要求：

- 实现 SOCKS5 的 CONNECT 命令。这是 TCP 转发的最低要求。
- 需要 UDP 时实现 UDP ASSOCIATE。mihomo 文档说明，上游不支持时开启 `udp` 会导致 UDP Associate 失败。
- HTTP 代理只有 TCP。
- mihomo 对 socks5 节点的域名处理方式（交给代理解析还是本地解析后发 IP）随客户端分支而异，未核对。实现时两种请求都要支持：收到域名时走 VPN 的 DNS，收到 IP 时直接连接。

## 6. 多配置保存

- 配置只保存 secret reference（`op://vault/item/field`），不保存密码。配置文件可以用 tauri-plugin-store 明文保存。
- 不使用 1Password 时的手动密码：默认不保存。可以把“写入系统密钥环”做成可选项。
- 代理模式特有的配置项：监听地址和端口、是否启用 HTTP 代理、是否启用访问认证。
- 界面选择条目和字段时，可以用 `op item get <item> --format json` 获取每个字段的 `reference`。

## 7. 1Password 集成

### 7.1 可选路径

| 路径 | 交互 | 对 Rust 的可用性 | 限制 |
|---|---|---|---|
| `op` CLI + 桌面应用集成 | 首次及会话过期后需要系统认证 | 子进程调用，没有 SDK 依赖 | `op` 必须系统安装。授权范围是整个账户 |
| `op` CLI + service account | 无 | 子进程调用 | token 需要本地保存。不能访问 Personal、Private、Employee 保险库。有速率限制 |
| SDK + 桌面应用集成 | 同 CLI | 只有 Go、JavaScript、Python | 桌面应用另有一个 SDK 开关。SDK 处于 version 0 |
| REST API | 无 | — | 只有 Events、Users、Partnership、Connect，没有供本地应用读取条目的接口 |

选定第一条路径。

### 7.2 授权模型

来源：1Password CLI 的 app integration security 文档（文档确认）。

- 按账户授权。提示里显示账户名和发起进程。
- 授权后建立 10 分钟会话，每次使用自动刷新。不活动 10 分钟过期。单次授权上限 12 小时。
- 1Password 应用处于锁定状态时，已有授权全部失效。此时发起授权会顺带解锁应用。
- 每个账户需要单独授权。多个账户时用 `--account` 或 `OP_ACCOUNT` 指定。

对本项目的含义：每次点击连接时，上一次使用 `op` 多半已超过 10 分钟，通常会出现一次系统认证提示。认证有效期内断线重连由 OpenConnect 完成，不再读取凭证。

```mermaid
sequenceDiagram
  autonumber
  participant UI as 本应用
  participant OP as op 子进程
  participant APP as 1Password 桌面应用
  participant POL as PolKit 认证代理
  UI->>OP: op read "op://vault/item/password"
  OP->>APP: 通过 Unix socket 请求
  alt 会话有效
    APP-->>OP: 返回值
  else 会话过期，或应用处于锁定状态
    APP->>POL: 请求系统认证
    POL-->>APP: 用户通过指纹或密码确认
    APP-->>OP: 返回值
  end
  OP-->>UI: 标准输出
```

### 7.3 Linux 上的机制和限制

| 事项 | 内容 | 状态 |
|---|---|---|
| 通信方式 | `op` 通过 Unix socket 连接桌面应用。本机 1Password 进程监听 `/run/user/1000/s.sock`，应为集成所用，未确认 | 已验证（socket 存在） |
| 身份校验 | `op` 二进制需要 setgid 到 `onepassword-cli` 组，桌面应用按 GID 校验 | 文档确认 |
| 安装步骤 | `groupadd onepassword-cli`、`chgrp onepassword-cli /usr/bin/op`、`chmod g+s /usr/bin/op`，需要 root。AUR 包名 `1password-cli`，当前版本 2.44.0 | 文档确认 |
| 不能随应用分发 | Tauri sidecar 捆绑的 `op` 没有上述属性。应用要检测 `op` 是否存在并引导用户安装 | 推断自上一行 |
| 认证提示 | 通过 PolKit 弹出，要求桌面会话中有 PolKit 认证代理。本机满足 | 已验证 |
| 配置文件权限 | `op` 读取 `~/.config/1Password/settings/settings.json`，权限必须是 600，否则跳过读取并报集成不可用 | 社区报告 |
| 调用方所有权限制 | 2023 年 6 月之前，调用方二进制及其上级目录必须由 root 拥有。1Password for Linux 8.10 起取消 | 社区帖中 1Password 员工确认 |
| 无控制终端被拒 | 1Password 只向有控制终端的进程授予 `op` 授权（官方文档：authorization is confined to a terminal session）。进程没有控制终端时 `op` 无法建立授权：桌面应用日志为 `failed to update client info: InvalidClientInfo` 后断开，`op` 侧报 `authorization timeout`。授权一旦建立，10 分钟滑动窗口内不再要求授权，并且不绑定具体的 tty。来源最初是 2026-03 的社区报告（COSMIC，称 GNOME 下不复现）；本机 GNOME + Wayland 下实测存在 | 本机实测，2026-12-28 |

最后一条对本应用的影响：Tauri 应用从桌面启动器启动时没有控制终端，属于同一场景，本机已复现（从启动台启动失败，从终端启动正常，两者交替验证）。处理方式：应用检测到自身没有控制终端时，为每个 `op` 子进程分配一个伪终端作为控制终端（`src-tauri/src/onepassword.rs`），`op` 的标准输入输出保持重定向，不经过伪终端。由于授权窗口不绑定 tty，每次调用新建伪终端即可，不需要常驻进程。

验证时注意两点：`op whoami` 在桌面集成模式下总是报 `account is not signed in`，不能用它判断授权状态，要用 `op vault list`；`cargo run` / `cargo test` 启动的进程继承 shell 的控制终端，复现不了这个问题，必须用 `setsid` 去掉控制终端再测。

### 7.4 读取凭证

| 内容 | 命令 |
|---|---|
| 密码 | `op read "op://<vault>/<item>/password"` |
| TOTP | `op read "op://<vault>/<item>/one-time password?attribute=otp"`，返回当前验证码 |
| 条目元数据 | `op item get <item> --format json`，每个字段带 `reference` |

接入点：在 `authentication_handler` 收到第二因素表单时读取 TOTP 并 `set_value`，不要提前读取。

限制：`op` 不返回验证码的剩余有效期。失败后需要重新走一次表单。部分网关会拒绝重复提交同一个验证码，未核对。

SSO 场景下应用不调用 `op`。1Password 只通过浏览器扩展在 IdP 页面自动填充。

```mermaid
flowchart TD
  START["点击连接"] --> AUTH["obtain_cookie"]
  AUTH -->|"表单：用户名和密码"| PW["op read 密码"]
  PW --> SUB1["Submit"]
  SUB1 -->|"表单：第二因素"| OTP["op read TOTP"]
  OTP --> SUB2["Submit"]
  SUB2 --> CSTP
  AUTH -->|"SSO URL"| BROWSER["系统浏览器打开 IdP 页面<br/>1Password 浏览器扩展自动填充"]
  BROWSER -->|"回跳 [::1]:29786"| CSTP["make_cstp_connection"]
  CSTP --> TUNFD["setup_tun_fd + setup_dtls + run_mainloop"]
```

### 7.5 设计约束

- 凭证由应用进程读取。`op` 需要用户会话的 socket、PTY 和 PolKit 代理，在 root 下无法工作。本项目没有特权进程，这一点自然满足。
- 授权范围是整个账户，不能限制到单个条目。应用只读取配置里声明的引用。
- 密码不落盘。只在内存中传给认证回调。
- 企业账户可以由管理员关闭 CLI 集成。应用需要检测并提示。
- `op` 和桌面应用的版本需要匹配。启动时检测 `op --version`。

### 7.6 风险

| 风险 | 说明 | 处理方向 |
|---|---|---|
| 无法零交互 | 授权模型决定 | 界面上说明。连接前预检 |
| 无控制终端被拒 | 从启动器启动的应用没有控制终端，GNOME 下同样被拒，已实测 | 已处理：没有控制终端时给 `op` 分配一个伪终端作为控制终端（`posix_openpt` + `setsid` + `TIOCSCTTY`） |
| 会话与 PTY 绑定 | 每次调用新建 PTY 都是一个新会话 | 已实测：授权窗口不绑定 tty，同一用户会话内新建的 PTY 在 10 分钟窗口内直接可用，不需要常驻进程。只在同一 cgroup scope 内验证过 |
| 授权范围 | 整个账户 | 只读取配置里声明的引用 |
| 企业策略 | 管理员可以关闭 CLI 集成 | 检测错误并提示 |
| 外部依赖 | `op` 和桌面应用版本需要匹配 | 启动时检测并提示 |
| 个人保险库 | service account 读不到 Personal、Private、Employee | 主路径使用桌面应用集成，不受影响 |

### 7.7 官方先例

1Password for VS Code 扩展由 VS Code 进程调用 `op`，属于图形界面进程调用 CLI 的官方用法。扩展要求用户自行安装 `op` 并开启桌面应用集成。

## 8. 待验证事项

### 8.1 1Password（需要先安装 `op`）

| # | 事项 | 做法 | 需要用户参与 |
|---|---|---|---|
| P1 | `op` 集成可用 | 安装 `1password-cli`（AUR，需要 sudo）。在桌面应用 Settings → Developer 打开 "Integrate with 1Password CLI"。终端执行 `op vault list` | 安装并开启开关 |
| P2 | 无 PTY 调用 | `setsid -w op vault list`，观察是否弹出 PolKit 提示 | 确认提示 |
| P3 | TOTP 读取 | 在无 tty 的进程里执行 `op read ...?attribute=otp`，记录提示中的进程名和耗时 | 提供一个测试条目 |
| P4 | PTY 临时办法 | `script -qec 'op vault list' /dev/null` | 确认提示 |
| P5 | 会话复用 | 10 分钟内连续两次 `op read`，确认第二次不再提示 | 确认 |
| P6 | 验证码重复提交 | 网关拒绝同一个 TOTP 验证码时，重新走表单是否可用 | 需要测试网关 |

### 8.2 代理模式

| # | 事项 | 条件 |
|---|---|---|
| N1 | OpenConnect 主循环在 socketpair 上的真实读写和 DTLS 数据 | 需要测试网关 |
| N2 | tokio 异步桥接和吞吐 | 实现阶段 |
| N3 | SOCKS5 UDP ASSOCIATE | 实现阶段 |
| N4 | Clash 实际对接 | 实现阶段 |
| N5 | 网关下发 IPv6 地址时的行为 | 取决于网关 |
| N6 | 重连后地址变化时存量连接的处理 | 实现阶段 |

### 8.3 网关相关

| # | 事项 | 说明 |
|---|---|---|
| G1 | 认证流程 | 表单字段类型、证书校验方式 |
| G2 | 是否 SAML SSO | 决定是否走外部浏览器流程 |
| G3 | 是否要求 CSD/HostScan | 决定是否需要 wrapper 脚本 |
| G4 | 客户端版本检查 | 9.20 更改了默认 User-Agent 以兼容较新的 Cisco 服务器，需确认目标网关接受 |

## 9. 需要用户决定或提供

决定：

1. 协议栈基座。建议先用 `smoltcp`。
2. 代理的监听地址和端口。
3. 是否启用 HTTP 代理。
4. 是否启用代理访问认证。
5. 非 1Password 用户的密码保存方式。

提供：

1. 测试网关的地址和测试账号，用于 N1 和 8.3 的全部事项。
2. 一个用于 P3 的 1Password 测试条目。
3. 是否同意安装 `1password-cli`。

UI 设计在后续会话中进行。

## 10. 参考链接

| 内容 | 链接 |
|---|---|
| anyconnect-rs 仓库 | https://github.com/networks-rs/anyconnect-rs |
| anyconnect 文档 | https://docs.rs/anyconnect |
| anyconnect-sys 文档 | https://docs.rs/anyconnect-sys |
| OpenConnect 更新日志 | https://www.infradead.org/openconnect/changelog.html |
| OpenConnect #851 | https://gitlab.com/openconnect/openconnect/-/issues/851 |
| smoltcp | https://docs.rs/smoltcp |
| netstack-smoltcp | https://docs.rs/netstack-smoltcp |
| tcpip | https://docs.rs/tcpip |
| ipstack | https://github.com/narrowlink/ipstack |
| wireproxy（同类先例） | https://github.com/windtf/wireproxy |
| 1Password CLI 安全模型 | https://developer.1password.com/docs/cli/app-integration-security |
| 1Password CLI 入门 | https://developer.1password.com/docs/cli/get-started |
| 1Password 桌面应用集成 | https://developer.1password.com/docs/cli/app-integration |
| 1Password secret reference 语法 | https://developer.1password.com/docs/cli/secret-reference-syntax |
| 1Password SDK 安全模型 | https://developer.1password.com/docs/sdks/desktop-app-integrations |
| 1Password SDK 概念 | https://developer.1password.com/docs/sdks/concepts |
| 社区帖：从非 root 拥有的程序调用 CLI | https://www.1password.community/developers-76/calling-the-cli-from-a-go-program-11590 |
| 社区帖：无 PTY 调用被拒 | https://www.1password.community/developers-69/linux-1password-cli-annot-connect-to-the-desktop-app-1112 |
| AUR 1password-cli | https://aur.archlinux.org/packages/1password-cli |
| mihomo SOCKS 节点 | https://wiki.metacubex.one/en/config/proxies/socks/ |

## 附录 A：环境备注与探测文件

探测文件在 `/tmp/opencode/yacc-research/`。这是临时目录，可能被清理，本文档已收录其中的关键代码。

| 路径 | 内容 |
|---|---|
| `probe/`、`probe-build.log` | `anyconnect` 0.1.2 编译和运行探测 |
| `pairprobe/`、`pairprobe-run.log` | socketpair 加 smoltcp 的数据通路探测，含完整源码 |
| `pairprobe-first-run-blocked.log` | B 端未设非阻塞时的运行日志 |
| `safe/`、`sys/` | 解包后的 crate 源码 |

环境问题：

- 本机 cargo 全局镜像 `rsproxy.cn` 在调研期间返回 504。探测使用独立的 `CARGO_HOME` 直连官方源完成，没有改动全局配置。直连下载较慢，首次构建约 13 分钟。
- 通过代理访问 GitHub API 被限流，直连正常。
- Cargo 不允许同一个 `[source.*]` 表在全局和项目级配置中各定义一次。

## 附录 B：对调研过程中口头结论的更正

| 当时的说法 | 实际情况 | 依据 |
|---|---|---|
| `anyconnect` 的构建没有启用 `HAVE_VHOST` | 启用了。`setup_tun_fd` 会尝试 vhost，失败后回退 | 运行日志 |
| TUN 模式下可以由应用在非特权状态下创建 TUN | 不行。需要 `CAP_NET_ADMIN` | V1 |
| 首版需要 GUI 进程加特权 helper | 代理模式不需要，单进程即可 | 已定决策 |
| `netstack-smoltcp` 可以用于代理模式 | 不支持主动连接 | docs.rs |
| `openconnect_setup_tun_fd` 不产生额外日志 | 产生两条 vhost 相关日志 | 运行日志 |

