//! Helpers for tests that need the remote side of the tunnel.
//!
//! The tests play the remote network on OpenConnect's end of the socketpair:
//! they read the IP packets the stack sends and write the ones the stack
//! should receive. No gateway is involved.

use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::fd::OwnedFd,
    os::unix::net::UnixDatagram,
    time::{Duration, Instant},
};

use crate::stack::{StackNet, device};

pub const LOCAL: [u8; 4] = [10, 9, 0, 2];
pub const REMOTE: [u8; 4] = [10, 9, 0, 1];
pub const REMOTE_PORT: u16 = 443;
/// Upper bound for any single wait in the tests.
pub const WAIT: Duration = Duration::from_secs(5);

pub const FIN: u8 = 0x01;
pub const SYN: u8 = 0x02;
pub const RST: u8 = 0x04;
pub const PSH: u8 = 0x08;
pub const ACK: u8 = 0x10;

pub fn net() -> StackNet {
    StackNet {
        address: Ipv4Addr::from(LOCAL),
        prefix: 24,
        gateway: Ipv4Addr::from(REMOTE),
        mtu: 1400,
        dns: vec![Ipv4Addr::from(REMOTE)],
    }
}

/// The remote host the tests connect to.
pub fn target() -> SocketAddr {
    SocketAddr::new(ipv4(REMOTE), REMOTE_PORT)
}

pub fn ipv4(address: [u8; 4]) -> IpAddr {
    IpAddr::V4(Ipv4Addr::from(address))
}

pub fn runtime() -> tokio::runtime::Runtime {
    // Sockets and timers are both needed: the proxy tests talk to a real listener.
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .unwrap()
}

/// OpenConnect's end of the socketpair. Tests drive it from their own thread.
pub struct Peer {
    sock: UnixDatagram,
}

impl Peer {
    /// Creates the pair; the second item is the stack's end.
    pub fn pair() -> (Self, OwnedFd) {
        let (tunnel_end, stack_end) = device::socketpair().unwrap();
        let sock = UnixDatagram::from(tunnel_end);
        sock.set_nonblocking(true).unwrap();
        (Self { sock }, stack_end)
    }

    /// Reads one IP packet; fails the test when none arrives within `WAIT`.
    pub fn read(&self, what: &str) -> Vec<u8> {
        let deadline = Instant::now() + WAIT;
        let mut buffer = vec![0u8; 4096];
        loop {
            match self.sock.recv(&mut buffer) {
                Ok(length) => {
                    buffer.truncate(length);
                    return buffer;
                }
                Err(error)
                    if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) => panic!("timed out waiting for {what}: {error}"),
            }
        }
    }

    pub fn write(&self, packet: &[u8]) {
        self.sock.send(packet).unwrap();
    }
}

// ---------- packet helpers, written out so the tests need no wire API ----------

fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut index = 0;
    while index + 1 < data.len() {
        sum += u16::from_be_bytes([data[index], data[index + 1]]) as u32;
        index += 2;
    }
    if index < data.len() {
        sum += u32::from(data[index]) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn l4_checksum(source: [u8; 4], destination: [u8; 4], protocol: u8, segment: &[u8]) -> u16 {
    let mut pseudo = Vec::with_capacity(12 + segment.len());
    pseudo.extend_from_slice(&source);
    pseudo.extend_from_slice(&destination);
    pseudo.push(0);
    pseudo.push(protocol);
    pseudo.extend_from_slice(&(segment.len() as u16).to_be_bytes());
    pseudo.extend_from_slice(segment);
    checksum(&pseudo)
}

/// Wraps a segment whose checksum field is still zero. TCP keeps it at offset
/// 16, UDP at offset 6.
fn ipv4_packet(source: [u8; 4], destination: [u8; 4], protocol: u8, mut l4: Vec<u8>) -> Vec<u8> {
    let total = 20 + l4.len();
    let mut header = vec![
        0x45,
        0x00,
        u8::try_from((total >> 8) & 0xff).unwrap(),
        u8::try_from(total & 0xff).unwrap(),
        0x00,
        0x00,
        0x40,
        0x00,
        64,
        protocol,
        0x00,
        0x00,
    ];
    header.extend_from_slice(&source);
    header.extend_from_slice(&destination);
    let header_checksum = checksum(&header);
    header[10] = u8::try_from((header_checksum >> 8) & 0xff).unwrap();
    header[11] = u8::try_from(header_checksum & 0xff).unwrap();
    let offset = if protocol == 6 { 16 } else { 6 };
    assert_eq!(
        &l4[offset..offset + 2],
        &[0, 0],
        "checksum placeholder was overwritten"
    );
    let l4_checksum = l4_checksum(source, destination, protocol, &l4);
    l4[offset] = u8::try_from((l4_checksum >> 8) & 0xff).unwrap();
    l4[offset + 1] = u8::try_from(l4_checksum & 0xff).unwrap();
    header.extend_from_slice(&l4);
    header
}

/// Builds one TCP segment wrapped in an IPv4 packet. Explicit fields keep
/// the tests independent of any wire-format API.
#[allow(clippy::too_many_arguments)]
pub fn tcp_segment(
    source: [u8; 4],
    destination: [u8; 4],
    source_port: u16,
    destination_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    payload: &[u8],
) -> Vec<u8> {
    let mut segment = Vec::with_capacity(20 + payload.len());
    segment.extend_from_slice(&source_port.to_be_bytes());
    segment.extend_from_slice(&destination_port.to_be_bytes());
    segment.extend_from_slice(&seq.to_be_bytes());
    segment.extend_from_slice(&ack.to_be_bytes());
    segment.push(5 << 4); // data offset 20, no options
    segment.push(flags);
    segment.extend_from_slice(&65535u16.to_be_bytes()); // window
    segment.extend_from_slice(&[0, 0]); // checksum placeholder
    segment.extend_from_slice(&[0, 0]); // urgent pointer
    segment.extend_from_slice(payload);
    ipv4_packet(source, destination, 6, segment)
}

pub fn udp_datagram(
    source: [u8; 4],
    destination: [u8; 4],
    source_port: u16,
    destination_port: u16,
    payload: &[u8],
) -> Vec<u8> {
    let mut datagram = Vec::with_capacity(8 + payload.len());
    datagram.extend_from_slice(&source_port.to_be_bytes());
    datagram.extend_from_slice(&destination_port.to_be_bytes());
    datagram.extend_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
    datagram.extend_from_slice(&[0, 0]); // checksum placeholder
    datagram.extend_from_slice(payload);
    ipv4_packet(source, destination, 17, datagram)
}

/// Fields of a TCP segment read from the tunnel. Owns its payload, so it
/// does not borrow the buffer it was parsed from.
pub struct Tcp {
    pub source: [u8; 4],
    pub destination: [u8; 4],
    pub source_port: u16,
    pub destination_port: u16,
    pub seq: u32,
    pub ack: u32,
    pub flags: u8,
    pub payload: Vec<u8>,
}

fn addresses(packet: &[u8]) -> ([u8; 4], [u8; 4]) {
    let source = [packet[12], packet[13], packet[14], packet[15]];
    let destination = [packet[16], packet[17], packet[18], packet[19]];
    (source, destination)
}

pub fn parse_tcp(packet: &[u8]) -> Tcp {
    assert_eq!(packet[0] >> 4, 4, "not IPv4");
    assert_eq!(packet[9], 6, "not TCP");
    let (source, destination) = addresses(packet);
    let segment = &packet[usize::from(packet[0] & 0x0f) * 4..];
    let offset = usize::from(segment[12] >> 4) * 4;
    Tcp {
        source,
        destination,
        source_port: u16::from_be_bytes([segment[0], segment[1]]),
        destination_port: u16::from_be_bytes([segment[2], segment[3]]),
        seq: u32::from_be_bytes([segment[4], segment[5], segment[6], segment[7]]),
        ack: u32::from_be_bytes([segment[8], segment[9], segment[10], segment[11]]),
        flags: segment[13],
        payload: segment[offset..].to_vec(),
    }
}

/// Returns `(source_port, destination_port, payload)`.
pub fn parse_udp(packet: &[u8]) -> (u16, u16, Vec<u8>) {
    assert_eq!(packet[9], 17, "not UDP");
    let datagram = &packet[usize::from(packet[0] & 0x0f) * 4..];
    let length = usize::from(u16::from_be_bytes([datagram[4], datagram[5]]));
    (
        u16::from_be_bytes([datagram[0], datagram[1]]),
        u16::from_be_bytes([datagram[2], datagram[3]]),
        datagram[8..length].to_vec(),
    )
}

/// Completes the handshake for a SYN read from the tunnel.
pub fn accept(peer: &Peer, syn: &Tcp, server_seq: u32) {
    peer.write(&tcp_segment(
        REMOTE,
        LOCAL,
        syn.destination_port,
        syn.source_port,
        server_seq,
        syn.seq.wrapping_add(1),
        SYN | ACK,
        b"",
    ));
    let ack = parse_tcp(&peer.read("final ACK"));
    assert_eq!(
        ack.flags & (SYN | FIN | RST),
        0,
        "handshake ACK carries no other flag"
    );
}

/// Sends one data segment from the remote host and waits for its ACK.
pub fn send_and_await_ack(peer: &Peer, syn: &Tcp, seq: u32, ack: u32, payload: &[u8]) {
    peer.write(&tcp_segment(
        REMOTE,
        LOCAL,
        syn.destination_port,
        syn.source_port,
        seq,
        ack,
        PSH | ACK,
        payload,
    ));
    // The ACK may be merged with data the application wrote meanwhile, so
    // only the acknowledgement itself is checked.
    let confirmation = parse_tcp(&peer.read("ACK of the data"));
    assert_eq!(confirmation.flags & (SYN | FIN | RST), 0);
    assert_eq!(
        confirmation.ack,
        seq.wrapping_add(u32::try_from(payload.len()).unwrap())
    );
}
