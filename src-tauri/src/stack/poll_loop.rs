//! The thread that owns the smoltcp interface and every socket.
//!
//! The loop moves packets between the tunnel and smoltcp, copies payload
//! between smoltcp buffers and the per-connection queues, and services the
//! commands sent by [`Stack`](super::Stack). It sleeps in `poll(2)` on the
//! tunnel fd and a wake pipe until a packet, a command or a timer is due.

use std::{
    collections::HashMap,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::fd::{AsRawFd, OwnedFd, RawFd},
    sync::{Arc, mpsc::Receiver},
    time::Instant,
};

use bytes::Bytes;
use smoltcp::{
    iface::{Interface, SocketHandle, SocketSet},
    socket::{
        tcp::{self, RecvError, State},
        udp,
    },
    storage::PacketBuffer,
    time::Instant as SmolInstant,
    wire::{IpAddress, IpEndpoint},
};

use super::{
    Command, ConnStatus, FIRST_EPHEMERAL_PORT, HIGH_WATER, LOW_WATER, MAX_POLL_WAIT, READ_CHUNK,
    REFUSED, RESET, STACK_CLOSED, TCP_BUFFER, TCP_KEEP_ALIVE, TCP_TIMEOUT, TcpShared, UDP_BUFFER,
    UDP_PACKETS, UdpShared, device::PairDevice, lock, smol_now,
};

/// Identifies a socket inside the loop's [`SocketSet`].
pub(crate) type Handle = SocketHandle;

pub(crate) struct PollLoop {
    device: PairDevice,
    iface: Interface,
    sockets: SocketSet<'static>,
    tcp: HashMap<Handle, Arc<TcpShared>>,
    udp: HashMap<Handle, Arc<UdpShared>>,
    commands: Receiver<Command>,
    tunnel_fd: RawFd,
    /// Kept open for the lifetime of the loop, so the wake pipe stays usable.
    wake_rx: OwnedFd,
    /// Address assigned to the stack; UDP sockets bind to it.
    local: IpAddress,
    next_port: u16,
    started: Instant,
    read_chunk: Vec<u8>,
    /// Reused list of handles, so iterations never borrow `self` twice.
    scratch: Vec<Handle>,
    quitting: bool,
}

impl PollLoop {
    pub(crate) fn new(
        device: PairDevice,
        iface: Interface,
        commands: Receiver<Command>,
        tunnel_fd: RawFd,
        wake_rx: OwnedFd,
        local: IpAddress,
        started: Instant,
    ) -> Self {
        Self {
            device,
            iface,
            sockets: SocketSet::new(vec![]),
            tcp: HashMap::new(),
            udp: HashMap::new(),
            commands,
            tunnel_fd,
            wake_rx,
            local,
            next_port: FIRST_EPHEMERAL_PORT,
            started,
            read_chunk: vec![0; READ_CHUNK],
            scratch: Vec::new(),
            quitting: false,
        }
    }

    pub(crate) fn run(&mut self) {
        let mut fds = [
            libc::pollfd {
                fd: self.tunnel_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.wake_rx.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        while !self.quitting {
            self.drain_commands();
            if self.quitting {
                break;
            }
            let now = self.now();
            let _ = self.iface.poll(now, &mut self.device, &mut self.sockets);
            self.pump_tcp();
            self.pump_udp();
            for fd in &mut fds {
                fd.revents = 0;
            }
            // SAFETY: `fds` stays initialized and its length is its element count.
            let ready = unsafe {
                libc::poll(
                    fds.as_mut_ptr(),
                    fds.len() as libc::c_ulong,
                    self.poll_timeout(now),
                )
            };
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    break;
                }
            }
            self.drain_wake_pipe();
        }
        self.shut_down();
    }

    fn now(&self) -> SmolInstant {
        smol_now(self.started.elapsed())
    }

    /// Milliseconds until smoltcp's next timer, capped so the loop also
    /// notices packets that arrive while it is busy.
    fn poll_timeout(&mut self, now: SmolInstant) -> i32 {
        let wait = self
            .iface
            .poll_delay(now, &self.sockets)
            .unwrap_or(MAX_POLL_WAIT)
            .min(MAX_POLL_WAIT);
        i32::try_from(wait.total_millis()).unwrap_or(i32::MAX)
    }

    fn drain_commands(&mut self) {
        while let Ok(command) = self.commands.try_recv() {
            if self.handle_command(command) {
                self.quitting = true;
                return;
            }
        }
    }

    /// Empties the wake pipe so the next wake-up is visible to `poll(2)`.
    fn drain_wake_pipe(&mut self) {
        let mut sink = [0u8; 256];
        let wake_fd = self.wake_rx.as_raw_fd();
        loop {
            // SAFETY: `sink` is valid for `sink.len()` bytes; the fd is
            // non-blocking, so a drain fails with EAGAIN instead of waiting.
            let read = unsafe { libc::read(wake_fd, sink.as_mut_ptr().cast(), sink.len()) };
            // A negative result is EAGAIN or a similar non-fatal condition.
            if read <= 0 || (read as usize) < sink.len() {
                break;
            }
        }
    }

    fn next_port(&mut self) -> u16 {
        let port = self.next_port;
        self.next_port = self.next_port.wrapping_add(1);
        if port == 0 { self.next_port() } else { port }
    }

    /// Returns `true` when the loop must stop.
    fn handle_command(&mut self, command: Command) -> bool {
        match command {
            Command::Connect {
                address,
                port,
                shared,
            } => {
                let mut socket = tcp::Socket::new(
                    tcp::SocketBuffer::new(vec![0; TCP_BUFFER]),
                    tcp::SocketBuffer::new(vec![0; TCP_BUFFER]),
                );
                socket.set_timeout(Some(TCP_TIMEOUT));
                socket.set_keep_alive(Some(TCP_KEEP_ALIVE));
                socket.set_nagle_enabled(false);
                let [a, b, c, d] = address.octets();
                let remote = IpEndpoint::new(IpAddress::v4(a, b, c, d), port);
                let local = self.next_port();
                if socket.connect(self.iface.context(), remote, local).is_err() {
                    shared.fail((io::ErrorKind::InvalidInput, "unreachable target"));
                    return false;
                }
                let handle = self.sockets.add(socket);
                *lock(&shared.handle) = Some(handle);
                self.tcp.insert(handle, shared);
            }
            Command::Abort { handle } => {
                // The loop removes sockets itself, so the handle may be gone.
                if self.tcp.contains_key(&handle) {
                    self.sockets.get_mut::<tcp::Socket>(handle).abort();
                }
            }
            Command::OpenUdp { shared, reply } => {
                let buffer = || {
                    PacketBuffer::new(
                        vec![udp::PacketMetadata::EMPTY; UDP_PACKETS],
                        vec![0; UDP_BUFFER],
                    )
                };
                let mut socket = udp::Socket::new(buffer(), buffer());
                let port = self.next_port();
                let result = socket
                    .bind((self.local, port))
                    .map_err(|_| io::Error::new(io::ErrorKind::AddrInUse, "no free UDP port"))
                    .map(|()| {
                        let handle = self.sockets.add(socket);
                        self.udp.insert(handle, shared);
                        handle
                    });
                let _ = reply.send(result);
            }
            Command::SendUdp {
                handle,
                data,
                target,
            } => {
                let IpAddr::V4(address) = target.ip() else {
                    return false;
                };
                let [a, b, c, d] = address.octets();
                let endpoint = IpEndpoint::new(IpAddress::v4(a, b, c, d), target.port());
                if self.udp.contains_key(&handle) {
                    let socket = self.sockets.get_mut::<udp::Socket>(handle);
                    // A full queue drops the datagram, as UDP allows.
                    let _ = socket.send_slice(&data, endpoint);
                }
            }
            Command::CloseUdp { handle } => {
                if self.udp.contains_key(&handle) {
                    let _ = self.sockets.remove(handle);
                    if let Some(shared) = self.udp.remove(&handle) {
                        lock(&shared.queues).closed = true;
                        shared.recv_waker.wake();
                    }
                }
            }
            Command::Quit => return true,
        }
        false
    }

    fn pump_tcp(&mut self) {
        self.scratch.clear();
        self.scratch.extend(self.tcp.keys().copied());
        for handle in self.scratch.iter().copied() {
            let Some(shared) = self.tcp.get(&handle).cloned() else {
                continue;
            };
            let open = {
                let socket = self.sockets.get_mut::<tcp::Socket>(handle);
                let mut queues = lock(&shared.queues);

                // Read the status through a short-lived guard: a guard kept
                // across the branch below would deadlock on the second lock.
                let connecting = matches!(*lock(&shared.status), ConnStatus::Connecting);
                if connecting {
                    if socket.state() == State::Established {
                        *lock(&shared.status) = ConnStatus::Connected;
                        shared.status_waker.wake();
                    } else if !socket.is_active() {
                        shared.fail(REFUSED);
                    }
                }

                while !queues.recv_closed && queues.incoming_bytes < HIGH_WATER {
                    match socket.recv_slice(&mut self.read_chunk) {
                        Ok(0) => break, // The receive buffer is empty.
                        Ok(length) => {
                            queues.incoming_bytes += length;
                            queues
                                .incoming
                                .push_back(Bytes::copy_from_slice(&self.read_chunk[..length]));
                        }
                        // The peer closed its write side; everything arrived.
                        Err(RecvError::Finished) => queues.recv_closed = true,
                        Err(RecvError::InvalidState) => break,
                    }
                }

                while socket.can_send() && !queues.outgoing.is_empty() {
                    match socket.send_slice(&queues.outgoing) {
                        Ok(0) => break,
                        Ok(sent) => {
                            let _ = queues.outgoing.split_to(sent);
                        }
                        Err(_) => {
                            queues.send_closed = true;
                            break;
                        }
                    }
                }
                if queues.send_closed && queues.outgoing.is_empty() {
                    socket.close();
                }

                let open = socket.is_open();
                if !open {
                    // Reaching CLOSED without a FIN means a reset or a timeout.
                    let established = matches!(*lock(&shared.status), ConnStatus::Connected);
                    if !queues.recv_closed && established {
                        queues.failure.get_or_insert(RESET);
                    }
                    queues.recv_closed = true;
                    queues.send_closed = true;
                }
                let readable = !queues.incoming.is_empty() || queues.recv_closed;
                let writable = queues.outgoing.len() < LOW_WATER || queues.send_closed;
                drop(queues);
                if readable {
                    shared.recv_waker.wake();
                }
                if writable {
                    shared.send_waker.wake();
                }
                open
            };
            if !open {
                let _ = self.sockets.remove(handle);
                self.tcp.remove(&handle);
            }
        }
    }

    fn pump_udp(&mut self) {
        self.scratch.clear();
        self.scratch.extend(self.udp.keys().copied());
        for handle in self.scratch.iter().copied() {
            let Some(shared) = self.udp.get(&handle).cloned() else {
                continue;
            };
            let socket = self.sockets.get_mut::<udp::Socket>(handle);
            let mut added = false;
            while let Ok((payload, meta)) = socket.recv() {
                if let Some(source) = std_endpoint(meta.endpoint) {
                    lock(&shared.queues)
                        .incoming
                        .push_back((Bytes::copy_from_slice(payload), source));
                    added = true;
                }
            }
            if added {
                shared.recv_waker.wake();
            }
        }
    }

    /// Fails every pending operation so no waiter is left behind.
    fn shut_down(&mut self) {
        for shared in self.tcp.values() {
            let connecting = matches!(*lock(&shared.status), ConnStatus::Connecting);
            if connecting {
                shared.fail(STACK_CLOSED);
            }
            let mut queues = lock(&shared.queues);
            queues.recv_closed = true;
            queues.send_closed = true;
            queues.failure.get_or_insert(STACK_CLOSED);
            drop(queues);
            shared.recv_waker.wake();
            shared.send_waker.wake();
        }
        for shared in self.udp.values() {
            lock(&shared.queues).closed = true;
            shared.recv_waker.wake();
        }
    }
}

/// Converts a smoltcp endpoint to a standard socket address. The stack is
/// IPv4 only, so the address always carries four octets.
pub(crate) fn std_endpoint(endpoint: IpEndpoint) -> Option<SocketAddr> {
    // The stack is IPv4 only, so this enum has that single variant. A `match`
    // keeps the code correct should the IPv6 feature ever be enabled.
    #[allow(clippy::infallible_destructuring_match)]
    let address = match endpoint.addr {
        IpAddress::Ipv4(address) => address,
    };
    let [a, b, c, d] = address.octets();
    Some(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(a, b, c, d)),
        endpoint.port,
    ))
}
