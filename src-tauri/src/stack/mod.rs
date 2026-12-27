//! Userspace TCP/IP stack (smoltcp) bound to the stack-side end of the
//! socketpair that replaces the TUN device.
//!
//! ```text
//!   proxy ── StackTcpStream / StackUdpSocket ── commands ──▶ poll loop
//!                                                          │ smoltcp
//!                                                  PairDevice (socketpair end B)
//!                                                          │ whole IP packets
//!                                             OpenConnect (socketpair end A)
//! ```
//!
//! One OS thread owns the smoltcp interface and every socket. Other tasks
//! reach it through a command channel and per-connection queues.

pub mod device;
pub mod dns;
mod poll_loop;
#[cfg(test)]
mod tests;

use std::{
    collections::VecDeque,
    fmt,
    future::Future,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    os::unix::net::UnixDatagram,
    pin::Pin,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Sender, SyncSender},
    },
    task::{Context, Poll},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use atomic_waker::AtomicWaker;
use bytes::{Bytes, BytesMut};
use smoltcp::{
    iface::{Config as IfaceConfig, Interface},
    time::{Duration as SmolDuration, Instant as SmolInstant},
    wire::{HardwareAddress, IpAddress, IpCidr},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub use dns::resolve;

/// First local port handed out to a socket.
const FIRST_EPHEMERAL_PORT: u16 = 49152;
/// Size of each smoltcp TCP buffer, receive and transmit.
const TCP_BUFFER: usize = 64 * 1024;
/// Bytes buffered for one direction before the peer is asked to wait.
const HIGH_WATER: usize = 256 * 1024;
const LOW_WATER: usize = 64 * 1024;
/// Limit for the handshake and for an idle connection, enforced by smoltcp.
const TCP_TIMEOUT: SmolDuration = SmolDuration::from_secs(30);
const TCP_KEEP_ALIVE: SmolDuration = SmolDuration::from_secs(30);
/// Capacity of one smoltcp UDP buffer: packets and bytes.
const UDP_PACKETS: usize = 128;
const UDP_BUFFER: usize = 256 * 1024;
/// Largest amount moved between a smoltcp buffer and a queue in one step.
const READ_CHUNK: usize = 16 * 1024;
/// Upper bound on the sleep between polls, so timers are never missed.
const MAX_POLL_WAIT: SmolDuration = SmolDuration::from_millis(500);
const FALLBACK_MTU: u16 = 1400;
const MIN_MTU: u16 = 576;
const MAX_MTU: u16 = 1500;
const FALLBACK_PREFIX: u8 = 24;

/// Why a connection ended. Kept as data so every reader can build its own error.
pub(crate) type Reason = (io::ErrorKind, &'static str);

pub(crate) const REFUSED: Reason = (
    io::ErrorKind::ConnectionRefused,
    "connection attempt failed",
);
pub(crate) const RESET: Reason = (
    io::ErrorKind::ConnectionReset,
    "connection reset by the peer",
);
pub(crate) const BROKEN_PIPE: Reason = (io::ErrorKind::BrokenPipe, "write side is closed");
pub(crate) const STACK_CLOSED: Reason = (io::ErrorKind::NotConnected, "stack is closed");

/// Network parameters assigned by the gateway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackNet {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Ipv4Addr,
    pub mtu: u16,
    pub dns: Vec<Ipv4Addr>,
}

impl StackNet {
    /// Converts the strings reported by `Client::network_config`.
    ///
    /// A missing gateway is replaced by the first host of the subnet. An
    /// all-zero netmask is treated as `/24`. DNS entries that are not IPv4
    /// addresses are dropped.
    pub fn new(
        address: &str,
        netmask: &str,
        gateway: Option<&str>,
        mtu: i32,
        dns: &[String],
    ) -> Result<Self, String> {
        let parse = |text: &str| {
            text.parse::<Ipv4Addr>()
                .map_err(|_| format!("invalid IPv4 address `{text}`"))
        };
        let address = parse(address)?;
        if address.is_unspecified() {
            return Err("the gateway assigned no IPv4 address".to_owned());
        }
        let raw_mask = u32::from(parse(netmask)?);
        let prefix = if raw_mask == 0 {
            FALLBACK_PREFIX
        } else {
            // The prefix length is the number of ones. The mask is valid only
            // when they form one run at the top, i.e. all remaining bits are 0.
            let ones = raw_mask.count_ones();
            if raw_mask.trailing_zeros() != 32 - ones {
                return Err(format!("invalid netmask `{netmask}`"));
            }
            u8::try_from(ones).unwrap_or(u8::MAX)
        };
        let gateway = match gateway {
            Some(text) => parse(text)?,
            None => Ipv4Addr::from((u32::from(address) & raw_mask).wrapping_add(1)),
        };
        let requested = u16::try_from(mtu).unwrap_or(FALLBACK_MTU);
        let mtu = if requested < MIN_MTU {
            FALLBACK_MTU
        } else {
            requested.min(MAX_MTU)
        };
        let dns = dns
            .iter()
            .filter_map(|server| server.parse::<Ipv4Addr>().ok())
            .collect();
        Ok(Self {
            address,
            prefix,
            gateway,
            mtu,
            dns,
        })
    }
}

/// Handshake state of one TCP connection, as seen by `Connect`.
#[derive(Debug)]
pub(crate) enum ConnStatus {
    Connecting,
    Connected,
    Failed(Arc<io::Error>),
}

#[derive(Debug, Default)]
pub(crate) struct TcpQueues {
    pub incoming: VecDeque<Bytes>,
    pub incoming_bytes: usize,
    pub outgoing: BytesMut,
    /// The remote end will not send more data.
    pub recv_closed: bool,
    /// The application called shutdown.
    pub send_closed: bool,
    pub failure: Option<Reason>,
}

/// State shared between one TCP connection and the poll loop.
#[derive(Debug)]
pub(crate) struct TcpShared {
    pub queues: Mutex<TcpQueues>,
    pub status: Mutex<ConnStatus>,
    pub handle: Mutex<Option<poll_loop::Handle>>,
    pub recv_waker: AtomicWaker,
    pub send_waker: AtomicWaker,
    pub status_waker: AtomicWaker,
}

impl TcpShared {
    pub fn new() -> Self {
        Self {
            queues: Mutex::new(TcpQueues::default()),
            status: Mutex::new(ConnStatus::Connecting),
            handle: Mutex::new(None),
            recv_waker: AtomicWaker::new(),
            send_waker: AtomicWaker::new(),
            status_waker: AtomicWaker::new(),
        }
    }

    /// Reports a failed handshake to `Connect`.
    pub fn fail(&self, reason: Reason) {
        *lock(&self.status) = ConnStatus::Failed(Arc::new(io::Error::new(reason.0, reason.1)));
        self.status_waker.wake();
    }
}

#[derive(Debug, Default)]
pub(crate) struct UdpQueues {
    pub incoming: VecDeque<(Bytes, SocketAddr)>,
    pub closed: bool,
}

/// State shared between one UDP socket and the poll loop.
#[derive(Debug, Default)]
pub(crate) struct UdpShared {
    pub queues: Mutex<UdpQueues>,
    pub recv_waker: AtomicWaker,
}

/// Messages sent to the poll loop.
pub(crate) enum Command {
    Connect {
        address: Ipv4Addr,
        port: u16,
        shared: Arc<TcpShared>,
    },
    /// Resets the connection right away.
    Abort {
        handle: poll_loop::Handle,
    },
    OpenUdp {
        shared: Arc<UdpShared>,
        reply: SyncSender<io::Result<poll_loop::Handle>>,
    },
    SendUdp {
        handle: poll_loop::Handle,
        data: Bytes,
        target: SocketAddr,
    },
    CloseUdp {
        handle: poll_loop::Handle,
    },
    Quit,
}

struct Inner {
    net: StackNet,
    /// `None` once the loop is gone; later commands fail immediately.
    commands: Mutex<Option<Sender<Command>>>,
    /// Write end of the pipe that wakes the poll loop.
    wake_tx: OwnedFd,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl fmt::Debug for Inner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StackInner")
            .field("net", &self.net)
            .finish_non_exhaustive()
    }
}

impl Inner {
    fn send(&self, command: Command) -> io::Result<()> {
        let mut slot = lock(&self.commands);
        let delivered = slot
            .as_ref()
            .is_some_and(|sender| sender.send(command).is_ok());
        if !delivered {
            *slot = None;
            return Err(io::Error::new(STACK_CLOSED.0, STACK_CLOSED.1));
        }
        self.wake();
        Ok(())
    }

    /// Pokes the poll loop through a non-blocking pipe. A full pipe means a
    /// wake-up is already pending, so the write result does not matter.
    fn wake(&self) {
        // SAFETY: the write end of the wake pipe stays open in `self`.
        let _ = unsafe { libc::write(self.wake_tx.as_raw_fd(), b"x".as_ptr().cast(), 1) };
    }
}

/// Handle to the stack. Dropping the last handle stops the poll loop.
#[derive(Debug)]
pub struct Stack {
    inner: Arc<Inner>,
}

/// Future returned by [`Stack::connect`].
#[derive(Debug)]
pub struct Connect {
    inner: Arc<Inner>,
    shared: Arc<TcpShared>,
}

impl Future for Connect {
    type Output = io::Result<StackTcpStream>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let status = lock(&this.shared.status);
        match &*status {
            ConnStatus::Connecting => {
                this.shared.status_waker.register(cx.waker());
                Poll::Pending
            }
            ConnStatus::Failed(error) => {
                Poll::Ready(Err(io::Error::new(error.kind(), error.to_string())))
            }
            ConnStatus::Connected => {
                // The loop records the handle before it reports `Connected`.
                let handle = lock(&this.shared.handle).expect("connected sockets have a handle");
                drop(status);
                Poll::Ready(Ok(StackTcpStream {
                    inner: this.inner.clone(),
                    handle,
                    shared: this.shared.clone(),
                }))
            }
        }
    }
}

/// A TCP connection through the tunnel, usable with tokio's async IO traits.
#[derive(Debug)]
pub struct StackTcpStream {
    inner: Arc<Inner>,
    handle: poll_loop::Handle,
    shared: Arc<TcpShared>,
}

/// A UDP socket through the tunnel.
#[derive(Debug)]
pub struct StackUdpSocket {
    inner: Arc<Inner>,
    handle: poll_loop::Handle,
    shared: Arc<UdpShared>,
}

impl Stack {
    /// Starts the poll loop on `stack_end`, one end of a `SOCK_DGRAM`
    /// socketpair. The other end goes to OpenConnect.
    pub fn spawn(stack_end: OwnedFd, net: StackNet) -> io::Result<Self> {
        let (wake_rx, wake_tx) = wake_pipe()?;
        let sock = Arc::new(UnixDatagram::from(stack_end));
        let mut device = device::PairDevice::new(sock, net.mtu)?;
        let tunnel_fd = device.tunnel_fd();
        let mut iface = Interface::new(
            IfaceConfig::new(HardwareAddress::Ip),
            &mut device,
            smol_now(Duration::ZERO),
        );
        let [a, b, c, d] = net.address.octets();
        let address = IpAddress::v4(a, b, c, d);
        iface.update_ip_addrs(|addrs| {
            let _ = addrs.push(IpCidr::new(address, net.prefix));
        });
        // Fails only for multicast or unspecified gateways, which were rejected.
        let _ = iface.routes_mut().add_default_ipv4_route(net.gateway);

        let (sender, receiver) = mpsc::channel();
        let started = Instant::now();
        let thread = thread::Builder::new()
            .name("yacc-stack".to_owned())
            .spawn(move || {
                poll_loop::PollLoop::new(
                    device, iface, receiver, tunnel_fd, wake_rx, address, started,
                )
                .run();
            })?;
        let inner = Inner {
            net,
            commands: Mutex::new(Some(sender)),
            wake_tx,
            thread: Mutex::new(Some(thread)),
        };
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// Starts a TCP connection to `target` through the tunnel.
    pub fn connect(&self, target: SocketAddr) -> io::Result<Connect> {
        let IpAddr::V4(address) = target.ip() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "IPv6 targets are not supported",
            ));
        };
        let shared = Arc::new(TcpShared::new());
        self.inner.send(Command::Connect {
            address,
            port: target.port(),
            shared: shared.clone(),
        })?;
        Ok(Connect {
            inner: self.inner.clone(),
            shared,
        })
    }

    /// Opens a UDP socket bound to an unused port. Returns as soon as the
    /// poll loop has created it.
    pub fn open_udp(&self) -> io::Result<StackUdpSocket> {
        let shared = Arc::new(UdpShared::default());
        let (reply, received) = mpsc::sync_channel(1);
        self.inner.send(Command::OpenUdp {
            shared: shared.clone(),
            reply,
        })?;
        let handle = match received.recv() {
            Ok(Ok(handle)) => handle,
            Ok(Err(error)) => return Err(error),
            Err(_) => return Err(io::Error::new(STACK_CLOSED.0, STACK_CLOSED.1)),
        };
        Ok(StackUdpSocket {
            inner: self.inner.clone(),
            handle,
            shared,
        })
    }

    /// Resolves `host` with the DNS servers of the VPN.
    pub async fn resolve(&self, host: &str) -> io::Result<Vec<Ipv4Addr>> {
        resolve(self, &self.inner.net.dns, host).await
    }

    /// Stops the poll loop. Every pending operation fails afterwards.
    pub fn close(&self) {
        let _ = self.inner.send(Command::Quit);
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.close();
        if let Some(thread) = lock(&self.inner.thread).take() {
            let _ = thread.join();
        }
    }
}

impl StackUdpSocket {
    /// Queues one datagram. Datagram semantics apply: a full queue drops it.
    pub async fn send_to(&self, buf: &[u8], target: SocketAddr) -> io::Result<usize> {
        self.inner.send(Command::SendUdp {
            handle: self.handle,
            data: Bytes::copy_from_slice(buf),
            target,
        })?;
        Ok(buf.len())
    }

    /// Waits for the next datagram.
    pub async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        std::future::poll_fn(|cx| {
            let mut queues = lock(&self.shared.queues);
            if let Some((data, source)) = queues.incoming.pop_front() {
                let length = data.len().min(buf.len());
                buf[..length].copy_from_slice(&data[..length]);
                return Poll::Ready(Ok((length, source)));
            }
            if queues.closed {
                return Poll::Ready(Err(io::Error::new(STACK_CLOSED.0, STACK_CLOSED.1)));
            }
            self.shared.recv_waker.register(cx.waker());
            Poll::Pending
        })
        .await
    }
}

impl Drop for StackUdpSocket {
    fn drop(&mut self) {
        let _ = self.inner.send(Command::CloseUdp {
            handle: self.handle,
        });
    }
}

impl AsyncRead for StackTcpStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let this = self.get_mut();
        let mut queues = lock(&this.shared.queues);
        if queues.incoming.front().is_some() {
            let mut chunk = queues.incoming.pop_front().expect("a chunk was present");
            let length = chunk.len().min(buf.remaining());
            buf.put_slice(&chunk[..length]);
            queues.incoming_bytes -= length;
            if length < chunk.len() {
                // The chunk did not fit; the rest waits at the front.
                queues.incoming.push_front(chunk.split_off(length));
            }
            // Space freed: the loop may keep draining the smoltcp buffer.
            drop(queues);
            this.inner.wake();
            return Poll::Ready(Ok(()));
        }
        if queues.recv_closed {
            return match queues.failure {
                Some(reason) => Poll::Ready(Err(io::Error::new(reason.0, reason.1))),
                None => Poll::Ready(Ok(())),
            };
        }
        this.shared.recv_waker.register(cx.waker());
        Poll::Pending
    }
}

impl AsyncWrite for StackTcpStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let mut queues = lock(&this.shared.queues);
        if let Some(reason) = queues.failure {
            return Poll::Ready(Err(io::Error::new(reason.0, reason.1)));
        }
        if queues.send_closed {
            return Poll::Ready(Err(io::Error::new(BROKEN_PIPE.0, BROKEN_PIPE.1)));
        }
        if queues.outgoing.len() >= HIGH_WATER {
            this.shared.send_waker.register(cx.waker());
            return Poll::Pending;
        }
        queues.outgoing.extend_from_slice(buf);
        drop(queues);
        this.inner.wake();
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if lock(&this.shared.queues).outgoing.is_empty() {
            return Poll::Ready(Ok(()));
        }
        this.shared.send_waker.register(cx.waker());
        Poll::Pending
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        lock(&this.shared.queues).send_closed = true;
        this.inner.wake();
        Poll::Ready(Ok(()))
    }
}

impl Drop for StackTcpStream {
    fn drop(&mut self) {
        let _ = self.inner.send(Command::Abort {
            handle: self.handle,
        });
    }
}

/// smoltcp time is relative, so the stack's uptime serves as its clock.
pub(crate) fn smol_now(elapsed: Duration) -> SmolInstant {
    SmolInstant::from_micros(i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX))
}

/// A mutex is only poisoned when a holder panicked. The poll loop never
/// panics while holding one, so recovering the value is safe.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Creates a non-blocking, close-on-exec pipe used to wake the poll loop.
fn wake_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` is a valid two-element array.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success both entries are open and owned solely by the caller.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in [&read, &write] {
        // SAFETY: both fds are open; `fcntl` reads the flag from the argument.
        unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        // SAFETY: as above.
        unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Ok((read, write))
}
