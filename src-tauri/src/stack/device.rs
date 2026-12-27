//! smoltcp `Device` over the stack-side end of the socketpair.
//!
//! OpenConnect reads and writes whole IP packets on the other end, so the
//! device must hand over exactly one packet per datagram. `SOCK_DGRAM`
//! preserves that boundary; `SOCK_STREAM` would not.

use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    os::unix::net::UnixDatagram,
    sync::Arc,
};

use bytes::Bytes;
use smoltcp::{
    phy::{Device, DeviceCapabilities, Medium},
    time::Instant,
};

/// Largest IP packet read in one datagram.
const READ_BUFFER: usize = 65_536;

/// Creates a connected pair of `AF_UNIX` / `SOCK_DGRAM` sockets.
/// Both ends are blocking and close-on-exec.
pub fn socketpair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` is a valid two-element array; on success both entries are open fds.
    let result = unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_DGRAM, 0, fds.as_mut_ptr()) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success both entries are open and owned solely by the caller.
    let pair = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // socketpair(2) does not set the flag on its own.
    set_cloexec(&pair.0)?;
    set_cloexec(&pair.1)?;
    Ok(pair)
}

/// Marks the descriptor close-on-exec. Errors other than an already closed
/// descriptor are ignored: the flag only matters for child processes.
fn set_cloexec(fd: &OwnedFd) -> io::Result<()> {
    // SAFETY: `fd` is open while borrowed and `F_SETFD` only reads the argument.
    let result = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// smoltcp device backed by one end of the socketpair.
pub struct PairDevice {
    sock: Arc<UnixDatagram>,
    caps: DeviceCapabilities,
    read_buffer: Vec<u8>,
}

impl PairDevice {
    /// Wraps a socketpair end. The socket is switched to non-blocking mode,
    /// because smoltcp requires `receive` to return instead of waiting.
    pub fn new(sock: Arc<UnixDatagram>, mtu: u16) -> io::Result<Self> {
        sock.set_nonblocking(true)?;
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = usize::from(mtu);
        Ok(Self {
            sock,
            caps,
            read_buffer: vec![0; READ_BUFFER],
        })
    }

    /// Raw descriptor watched by the poll loop for arriving packets.
    pub fn tunnel_fd(&self) -> RawFd {
        self.sock.as_raw_fd()
    }
}

/// One packet received from the tunnel.
pub struct RxToken(Bytes);

impl smoltcp::phy::RxToken for RxToken {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

/// Permission to send one packet into the tunnel.
pub struct TxToken(Arc<UnixDatagram>);

impl smoltcp::phy::TxToken for TxToken {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut packet = vec![0; len];
        let result = f(&mut packet);
        // One send per packet. A failure means the tunnel is gone; the poll
        // loop notices through its own error handling.
        let _ = self.0.send(&packet);
        result
    }
}

impl Device for PairDevice {
    type RxToken<'a> = RxToken;
    type TxToken<'a> = TxToken;

    fn receive(&mut self, _timestamp: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let received = self.sock.recv(&mut self.read_buffer).ok()?;
        let packet = Bytes::copy_from_slice(&self.read_buffer[..received]);
        Some((RxToken(packet), TxToken(self.sock.clone())))
    }

    fn transmit(&mut self, _timestamp: Instant) -> Option<Self::TxToken<'_>> {
        Some(TxToken(self.sock.clone()))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        self.caps.clone()
    }
}
