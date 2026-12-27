//! SOCKS5 server (RFC 1928) offering CONNECT and UDP ASSOCIATE.
//!
//! Only the no-authentication method is offered, so the listener belongs on
//! a trusted address. Streams and datagrams leave through the userspace
//! stack; names are resolved with the DNS servers of the VPN.

use std::{
    fmt, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional},
    net::{TcpListener, TcpStream, UdpSocket},
    time::timeout,
};

use crate::stack::{Stack, StackTcpStream};

const VERSION: u8 = 5;
/// The no-authentication method, RFC 1928 section 3.
const NO_AUTH: u8 = 0x00;
/// The username/password method, RFC 1928 section 3; the credentials travel
/// in a sub-negotiation described by RFC 1929.
const USERNAME_PASSWORD: u8 = 0x02;
/// Sent when no offered method is acceptable.
const NO_ACCEPTABLE_METHOD: u8 = 0xFF;
const SUBNEGOTIATION_VERSION: u8 = 0x01;
const AUTH_SUCCEEDED: u8 = 0x00;
const AUTH_FAILED: u8 = 0x01;
const ATYP_IPV4: u8 = 0x01;
const ATYP_DOMAIN: u8 = 0x03;
const ATYP_IPV6: u8 = 0x04;
const COMMAND_CONNECT: u8 = 1;
const COMMAND_BIND: u8 = 2;
const COMMAND_ASSOCIATE: u8 = 3;

/// Time a target gets to accept the connection and finish the handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A UDP association without traffic ends after this long.
const UDP_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// Largest UDP payload plus the largest SOCKS5 header.
const MAX_DATAGRAM: usize = 65_507 + 262;

/// BND.ADDR of CONNECT replies; clients do not rely on it.
const UNBOUND: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Connect,
    Bind,
    Associate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Ip(IpAddr),
    Domain(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    command: Command,
    target: Target,
    port: u16,
}

/// REP codes this server sends, RFC 1928 section 6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Reply {
    Succeeded = 0,
    GeneralFailure = 1,
    NetworkUnreachable = 3,
    HostUnreachable = 4,
    ConnectionRefused = 5,
    CommandNotSupported = 7,
    AddressTypeNotSupported = 8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseError {
    Version(u8),
    Reserved,
    Command(u8),
    AddressType(u8),
    NoMethod,
    /// The username/password sub-negotiation is malformed.
    Credentials,
    Domain,
    Truncated,
    Fragmented,
}

impl ParseError {
    /// Reply sent when a request cannot be understood.
    fn reply(self) -> Reply {
        match self {
            Self::AddressType(_) | Self::Domain => Reply::AddressTypeNotSupported,
            Self::Command(_) => Reply::CommandNotSupported,
            _ => Reply::GeneralFailure,
        }
    }

    const fn message(self) -> &'static str {
        match self {
            Self::Version(_) => "unsupported SOCKS version",
            Self::Reserved => "reserved byte is not zero",
            Self::Command(_) => "unknown command",
            Self::AddressType(_) => "unknown address type",
            Self::NoMethod => "no acceptable authentication method",
            Self::Credentials => "malformed username/password sub-negotiation",
            Self::Domain => "invalid domain name",
            Self::Truncated => "message is truncated",
            Self::Fragmented => "fragmented UDP datagrams are not supported",
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version(value) | Self::Command(value) | Self::AddressType(value) => {
                write!(formatter, "{} {value}", self.message())
            }
            _ => formatter.write_str(self.message()),
        }
    }
}

impl std::error::Error for ParseError {}

/// Credentials clients have to present. When the proxy is not open, that
/// is the only method offered, so no client can skip them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    username: String,
    password: String,
}

impl Credentials {
    pub fn new(username: String, password: String) -> Self {
        Self { username, password }
    }
}

/// Picks the authentication method from the client's offer: username/password
/// when credentials are configured, no authentication otherwise.
fn select_method(offer: &[u8], require_credentials: bool) -> Result<u8, ParseError> {
    let [version, count, methods @ ..] = offer else {
        return Err(ParseError::Truncated);
    };
    if *version != VERSION {
        return Err(ParseError::Version(*version));
    }
    if methods.len() != usize::from(*count) {
        return Err(ParseError::Truncated);
    }
    let wanted = if require_credentials {
        USERNAME_PASSWORD
    } else {
        NO_AUTH
    };
    if methods.contains(&wanted) {
        Ok(wanted)
    } else {
        Err(ParseError::NoMethod)
    }
}

/// Whether a presented user name and password are the configured ones. The
/// comparison does not stop at the first byte that differs.
fn credentials_match(username: &[u8], password: &[u8], credentials: &Credentials) -> bool {
    let same = |presented: &[u8], expected: &str| {
        let expected = expected.as_bytes();
        presented.len() == expected.len()
            && presented
                .iter()
                .zip(expected)
                .fold(0u8, |difference, (left, right)| difference | (left ^ right))
                == 0
    };
    same(username, &credentials.username) & same(password, &credentials.password)
}

/// Reads the username/password sub-negotiation (RFC 1929) and answers it.
/// A wrong pair is answered with a failure, after which the client is gone.
async fn authenticate(client: &mut TcpStream, credentials: &Credentials) -> io::Result<()> {
    let malformed = || io::Error::other(ParseError::Credentials);
    let mut header = [0u8; 2];
    client.read_exact(&mut header).await?;
    let [version, username_length] = header;
    if version != SUBNEGOTIATION_VERSION {
        return Err(malformed());
    }
    let mut username = vec![0u8; usize::from(username_length)];
    client.read_exact(&mut username).await?;
    let mut password_length = [0u8; 1];
    client.read_exact(&mut password_length).await?;
    let mut password = vec![0u8; usize::from(password_length[0])];
    client.read_exact(&mut password).await?;

    let accepted = credentials_match(&username, &password, credentials);
    let outcome = if accepted {
        AUTH_SUCCEEDED
    } else {
        AUTH_FAILED
    };
    client.write_all(&[SUBNEGOTIATION_VERSION, outcome]).await?;
    if accepted {
        Ok(())
    } else {
        Err(io::Error::other("socks5: wrong username or password"))
    }
}

/// Splits an address into the target and the port. Returns the bytes that
/// follow the request as well.
fn split_address(address_type: u8, rest: &[u8]) -> Result<(Target, u16, &[u8]), ParseError> {
    let (target, rest): (Target, &[u8]) = match address_type {
        ATYP_IPV4 => {
            let octets = *rest.first_chunk::<4>().ok_or(ParseError::Truncated)?;
            (Target::Ip(IpAddr::V4(Ipv4Addr::from(octets))), &rest[4..])
        }
        ATYP_DOMAIN => {
            let length = usize::from(*rest.first().ok_or(ParseError::Truncated)?);
            let name = rest.get(1..1 + length).ok_or(ParseError::Truncated)?;
            let name = std::str::from_utf8(name).map_err(|_| ParseError::Domain)?;
            if name.is_empty() {
                return Err(ParseError::Domain);
            }
            (Target::Domain(name.to_owned()), &rest[1 + length..])
        }
        ATYP_IPV6 => {
            let octets = *rest.first_chunk::<16>().ok_or(ParseError::Truncated)?;
            (Target::Ip(IpAddr::V6(Ipv6Addr::from(octets))), &rest[16..])
        }
        other => return Err(ParseError::AddressType(other)),
    };
    let port = *rest.first_chunk::<2>().ok_or(ParseError::Truncated)?;
    Ok((target, u16::from_be_bytes(port), &rest[2..]))
}

fn parse_request(bytes: &[u8]) -> Result<Request, ParseError> {
    let [version, command, reserved, address_type, rest @ ..] = bytes else {
        return Err(ParseError::Truncated);
    };
    if *version != VERSION {
        return Err(ParseError::Version(*version));
    }
    if *reserved != 0 {
        return Err(ParseError::Reserved);
    }
    let command = match *command {
        COMMAND_CONNECT => Command::Connect,
        COMMAND_BIND => Command::Bind,
        COMMAND_ASSOCIATE => Command::Associate,
        other => return Err(ParseError::Command(other)),
    };
    let (target, port, _) = split_address(*address_type, rest)?;
    Ok(Request {
        command,
        target,
        port,
    })
}

/// `(target, payload)` of one datagram in the UDP relay format, RFC 1928
/// section 7.
fn parse_udp_request(bytes: &[u8]) -> Result<(SocketAddr, &[u8]), ParseError> {
    let header = *bytes.first_chunk::<4>().ok_or(ParseError::Truncated)?;
    if header[2] != 0 {
        return Err(ParseError::Fragmented);
    }
    let (target, port, payload) = split_address(header[3], &bytes[4..])?;
    match target {
        Target::Ip(ip) => Ok((SocketAddr::new(ip, port), payload)),
        // A datagram destination received over the wire is always numeric.
        Target::Domain(_) => Err(ParseError::Domain),
    }
}

fn push_address(packet: &mut Vec<u8>, address: SocketAddr) {
    match address.ip() {
        IpAddr::V4(address) => {
            packet.push(ATYP_IPV4);
            packet.extend_from_slice(&address.octets());
        }
        IpAddr::V6(address) => {
            packet.push(ATYP_IPV6);
            packet.extend_from_slice(&address.octets());
        }
    }
    packet.extend_from_slice(&address.port().to_be_bytes());
}

fn encode_reply(reply: Reply, bound: SocketAddr) -> Vec<u8> {
    let mut packet = vec![VERSION, reply as u8, 0];
    push_address(&mut packet, bound);
    packet
}

fn encode_udp_reply(source: SocketAddr, payload: &[u8]) -> Vec<u8> {
    let mut packet = vec![0, 0, 0];
    push_address(&mut packet, source);
    packet.extend_from_slice(payload);
    packet
}

/// Reply code matching a failed connection attempt.
fn reply_for(error: &io::Error) -> Reply {
    match error.kind() {
        io::ErrorKind::ConnectionRefused => Reply::ConnectionRefused,
        io::ErrorKind::TimedOut => Reply::HostUnreachable,
        io::ErrorKind::InvalidInput => Reply::AddressTypeNotSupported,
        io::ErrorKind::NotConnected => Reply::NetworkUnreachable,
        _ => Reply::GeneralFailure,
    }
}

/// Resolves the request target to an address the stack can reach.
async fn target_address(stack: &Stack, request: &Request) -> Result<SocketAddr, Reply> {
    let port = request.port;
    match &request.target {
        Target::Ip(IpAddr::V4(address)) => Ok(SocketAddr::new(IpAddr::V4(*address), port)),
        Target::Ip(IpAddr::V6(_)) => Err(Reply::AddressTypeNotSupported),
        Target::Domain(name) => {
            // A numeric name needs no lookup.
            if let Ok(address) = name.parse::<Ipv4Addr>() {
                return Ok(SocketAddr::new(IpAddr::V4(address), port));
            }
            stack
                .resolve(name)
                .await
                .ok()
                .and_then(|addresses| addresses.first().copied())
                .map(|address| SocketAddr::new(IpAddr::V4(address), port))
                .ok_or(Reply::HostUnreachable)
        }
    }
}

/// Accepts connections until `listener` is closed. Every client is served by
/// its own task, so open relays end when the stack closes. With credentials,
/// clients have to present them before any request is honoured.
pub async fn serve(
    listener: TcpListener,
    stack: Arc<Stack>,
    credentials: Option<Credentials>,
) -> io::Result<()> {
    loop {
        let (client, peer) = listener.accept().await?;
        let stack = Arc::clone(&stack);
        let credentials = credentials.clone();
        tokio::spawn(async move {
            if let Err(error) = serve_client(client, stack, credentials).await {
                eprintln!("socks5: session with {peer} ended: {error}");
            }
        });
    }
}

/// Appends exactly `length` more bytes of the request being read.
async fn read_more(client: &mut TcpStream, request: &mut Vec<u8>, length: usize) -> io::Result<()> {
    let start = request.len();
    request.resize(start + length, 0);
    client.read_exact(&mut request[start..]).await?;
    Ok(())
}

async fn serve_client(
    mut client: TcpStream,
    stack: Arc<Stack>,
    credentials: Option<Credentials>,
) -> io::Result<()> {
    let mut offer = vec![0u8; 2];
    client.read_exact(&mut offer).await?;
    let count = usize::from(offer[1]);
    read_more(&mut client, &mut offer, count).await?;
    let method = match select_method(&offer, credentials.is_some()) {
        Ok(method) => method,
        Err(error @ ParseError::NoMethod) => {
            client.write_all(&[VERSION, NO_ACCEPTABLE_METHOD]).await?;
            return Err(io::Error::other(error));
        }
        // Nothing sensible can be sent to a client speaking another version.
        Err(error) => return Err(io::Error::other(error)),
    };
    client.write_all(&[VERSION, method]).await?;
    if let Some(credentials) = &credentials {
        authenticate(&mut client, credentials).await?;
    }

    let mut bytes = vec![0u8; 4];
    client.read_exact(&mut bytes).await?;
    let address_length = match bytes[3] {
        ATYP_IPV4 => 4,
        ATYP_IPV6 => 16,
        ATYP_DOMAIN => {
            read_more(&mut client, &mut bytes, 1).await?;
            usize::from(bytes[4])
        }
        _ => 0,
    };
    read_more(&mut client, &mut bytes, address_length + 2).await?;
    let request = match parse_request(&bytes) {
        Ok(request) => request,
        Err(error) => {
            client
                .write_all(&encode_reply(error.reply(), UNBOUND))
                .await?;
            return Err(io::Error::other(error));
        }
    };

    match request.command {
        Command::Connect => {
            let reply = match connect_through(&stack, &request).await {
                Ok(mut stream) => {
                    client
                        .write_all(&encode_reply(Reply::Succeeded, UNBOUND))
                        .await?;
                    // The relay ends when either side closes; nothing is left to report.
                    let _ = copy_bidirectional(&mut client, &mut stream).await;
                    return Ok(());
                }
                Err(reply) => reply,
            };
            client.write_all(&encode_reply(reply, UNBOUND)).await?;
            Ok(())
        }
        Command::Associate => {
            let relay_ip = client.local_addr()?.ip();
            // Binding to an unspecified address would hand clients an address
            // they cannot send to; the address they connected to works.
            let relay_ip = if relay_ip.is_unspecified() {
                client.peer_addr()?.ip()
            } else {
                relay_ip
            };
            let relay = match UdpSocket::bind(SocketAddr::new(relay_ip, 0)).await {
                Ok(relay) => relay,
                Err(error) => {
                    client
                        .write_all(&encode_reply(Reply::GeneralFailure, UNBOUND))
                        .await?;
                    return Err(error);
                }
            };
            let bound = relay.local_addr()?;
            client
                .write_all(&encode_reply(Reply::Succeeded, bound))
                .await?;
            relay_udp(&mut client, relay, &stack).await
        }
        Command::Bind => {
            client
                .write_all(&encode_reply(Reply::CommandNotSupported, UNBOUND))
                .await?;
            Ok(())
        }
    }
}

/// Resolves the target and completes the TCP handshake within
/// [`CONNECT_TIMEOUT`].
async fn connect_through(stack: &Stack, request: &Request) -> Result<StackTcpStream, Reply> {
    let address = target_address(stack, request).await?;
    // Starting the handshake only queues it; the wait below is bounded.
    let connect = match stack.connect(address) {
        Ok(connect) => connect,
        Err(error) => return Err(reply_for(&error)),
    };
    match timeout(CONNECT_TIMEOUT, connect).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(error)) => Err(reply_for(&error)),
        Err(_) => Err(Reply::HostUnreachable),
    }
}

/// Forwards datagrams between one client and the tunnel until the control
/// connection ends or the association runs idle.
async fn relay_udp(control: &mut TcpStream, relay: UdpSocket, stack: &Stack) -> io::Result<()> {
    let client_ip = control.peer_addr()?.ip();
    let remote = stack.open_udp()?;
    let mut owner: Option<SocketAddr> = None;
    let mut upstream = vec![0u8; MAX_DATAGRAM];
    let mut downstream = vec![0u8; MAX_DATAGRAM];
    let mut probe = [0u8; 1];
    loop {
        tokio::select! {
            // The control connection carries no payload: any input ends the association.
            result = control.read(&mut probe) => {
                return result.map(|_| ());
            }
            received = relay.recv_from(&mut upstream) => {
                let (length, source) = received?;
                // Only the association owner may send; its source port may vary.
                if source.ip() != client_ip {
                    continue;
                }
                owner.get_or_insert(source);
                if let Ok((target, payload)) = parse_udp_request(&upstream[..length]) {
                    let _ = remote.send_to(payload, target).await;
                }
            }
            received = remote.recv_from(&mut downstream) => {
                let (length, source) = received?;
                if let Some(owner) = owner {
                    let _ = relay.send_to(&encode_udp_reply(source, &downstream[..length]), owner).await;
                }
            }
            _ = tokio::time::sleep(UDP_IDLE_TIMEOUT) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORT: [u8; 2] = [0x01, 0xBB]; // 443

    fn request(command: u8) -> Vec<u8> {
        vec![
            VERSION, command, 0, ATYP_IPV4, 10, 9, 0, 1, PORT[0], PORT[1],
        ]
    }

    #[test]
    fn method_selection_offers_exactly_one_method() {
        // Open proxy: no authentication only.
        assert_eq!(select_method(&[5, 1, 0], false).unwrap(), NO_AUTH);
        assert_eq!(select_method(&[5, 2, 2, 0], false).unwrap(), NO_AUTH);
        assert_eq!(
            select_method(&[5, 1, 2], false),
            Err(ParseError::NoMethod),
            "username/password is not offered"
        );
        // With credentials: username/password only, so that it cannot be skipped.
        assert_eq!(select_method(&[5, 1, 2], true).unwrap(), USERNAME_PASSWORD);
        assert_eq!(
            select_method(&[5, 2, 0, 2], true).unwrap(),
            USERNAME_PASSWORD
        );
        assert_eq!(
            select_method(&[5, 1, 0], true),
            Err(ParseError::NoMethod),
            "no authentication is not offered"
        );
        assert_eq!(
            select_method(&[4, 1, 0], false),
            Err(ParseError::Version(4))
        );
        assert_eq!(select_method(&[5, 2, 0], false), Err(ParseError::Truncated));
        assert_eq!(select_method(&[], false), Err(ParseError::Truncated));
    }

    #[test]
    fn only_the_configured_pair_is_accepted() {
        let credentials = Credentials::new("alice".to_owned(), "s3cret".to_owned());
        assert!(credentials_match(b"alice", b"s3cret", &credentials));
        assert!(!credentials_match(b"alice", b"wrong", &credentials));
        assert!(!credentials_match(b"bob", b"s3cret", &credentials));
        assert!(
            !credentials_match(b"alice", b"s3cretx", &credentials),
            "a longer password"
        );
        assert!(!credentials_match(b"", b"", &credentials), "an empty pair");
    }

    #[test]
    fn requests_are_parsed_for_every_address_type() {
        let parsed = parse_request(&request(COMMAND_CONNECT)).unwrap();
        assert_eq!(
            parsed,
            Request {
                command: Command::Connect,
                target: Target::Ip(IpAddr::V4(Ipv4Addr::new(10, 9, 0, 1))),
                port: 443,
            }
        );

        let mut domain = vec![VERSION, COMMAND_ASSOCIATE, 0, ATYP_DOMAIN, 4];
        domain.extend_from_slice(b"corp");
        domain.extend_from_slice(&PORT);
        let parsed = parse_request(&domain).unwrap();
        assert_eq!(
            parsed,
            Request {
                command: Command::Associate,
                target: Target::Domain("corp".to_owned()),
                port: 443,
            }
        );

        let mut ipv6 = vec![VERSION, COMMAND_BIND, 0, ATYP_IPV6];
        ipv6.extend_from_slice(&[0u8; 16]);
        ipv6.extend_from_slice(&PORT);
        assert_eq!(parse_request(&ipv6).unwrap().command, Command::Bind);
    }

    #[test]
    fn malformed_requests_are_rejected() {
        assert_eq!(
            parse_request(&[
                4,
                COMMAND_CONNECT,
                0,
                ATYP_IPV4,
                10,
                9,
                0,
                1,
                PORT[0],
                PORT[1]
            ]),
            Err(ParseError::Version(4))
        );
        assert_eq!(
            parse_request(&[
                5,
                COMMAND_CONNECT,
                9,
                ATYP_IPV4,
                10,
                9,
                0,
                1,
                PORT[0],
                PORT[1]
            ]),
            Err(ParseError::Reserved)
        );
        assert_eq!(
            parse_request(&[5, 9, 0, ATYP_IPV4, 10, 9, 0, 1, PORT[0], PORT[1]]),
            Err(ParseError::Command(9))
        );
        assert_eq!(
            parse_request(&[5, COMMAND_CONNECT, 0, 2, 10, 9, 0, 1, PORT[0], PORT[1]]),
            Err(ParseError::AddressType(2))
        );
        assert_eq!(
            parse_request(&[5, COMMAND_CONNECT, 0, ATYP_DOMAIN, 4, b'c', 0, PORT[0]]),
            Err(ParseError::Truncated)
        );
        assert_eq!(
            parse_request(&[5, COMMAND_CONNECT, 0, ATYP_DOMAIN, 0, PORT[0], PORT[1]]),
            Err(ParseError::Domain),
            "an empty domain name is not an address"
        );
        assert_eq!(
            parse_request(&[5, COMMAND_CONNECT, 0]),
            Err(ParseError::Truncated)
        );
        assert_eq!(parse_request(&[]), Err(ParseError::Truncated));
    }

    #[test]
    fn errors_map_to_the_reply_clients_expect() {
        assert_eq!(
            ParseError::AddressType(9).reply(),
            Reply::AddressTypeNotSupported
        );
        assert_eq!(ParseError::Domain.reply(), Reply::AddressTypeNotSupported);
        assert_eq!(ParseError::Command(9).reply(), Reply::CommandNotSupported);
        assert_eq!(ParseError::Truncated.reply(), Reply::GeneralFailure);
    }

    #[test]
    fn replies_carry_the_bound_address() {
        assert_eq!(
            encode_reply(Reply::Succeeded, UNBOUND),
            vec![5, 0, 0, ATYP_IPV4, 0, 0, 0, 0, 0, 0]
        );
        let bound = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 1080);
        assert_eq!(
            encode_reply(Reply::HostUnreachable, bound),
            vec![5, 4, 0, ATYP_IPV4, 127, 0, 0, 1, 0x04, 0x38]
        );
        assert_eq!(encode_reply(Reply::CommandNotSupported, bound)[1], 7);
        let ipv6 = encode_reply(
            Reply::Succeeded,
            SocketAddr::new(IpAddr::V6([9; 16].into()), 1),
        );
        assert_eq!(
            (ipv6[0], ipv6[3], ipv6.len()),
            (5, ATYP_IPV6, 3 + 1 + 16 + 2)
        );
    }

    #[test]
    fn udp_datagrams_gain_and_lose_their_header() {
        let target = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 9, 0, 1)), 53);
        let datagram = encode_udp_reply(target, b"answer");
        assert_eq!(datagram.len(), 10 + 6);
        assert_eq!(parse_udp_request(&datagram), Ok((target, &b"answer"[..])));

        let mut domain = vec![0, 0, 0, ATYP_DOMAIN, 4];
        domain.extend_from_slice(b"corp");
        domain.extend_from_slice(&PORT);
        domain.extend_from_slice(b"x");
        assert_eq!(parse_udp_request(&domain), Err(ParseError::Domain));

        let fragment = vec![0, 0, 1, ATYP_IPV4, 10, 9, 0, 1, 0, 53];
        assert_eq!(parse_udp_request(&fragment), Err(ParseError::Fragmented));
        assert_eq!(parse_udp_request(&[0; 3]), Err(ParseError::Truncated));
    }

    #[test]
    fn failures_are_reported_with_matching_reply_codes() {
        for (kind, expected) in [
            (io::ErrorKind::ConnectionRefused, Reply::ConnectionRefused),
            (io::ErrorKind::TimedOut, Reply::HostUnreachable),
            (io::ErrorKind::InvalidInput, Reply::AddressTypeNotSupported),
            (io::ErrorKind::NotConnected, Reply::NetworkUnreachable),
            (io::ErrorKind::BrokenPipe, Reply::GeneralFailure),
        ] {
            assert_eq!(reply_for(&io::Error::new(kind, "")), expected);
        }
    }

    // ---------- end to end: a real client, the proxy, the stack and a fake tunnel ----------

    use crate::testsupport::{
        ACK, FIN, LOCAL, PSH, Peer, REMOTE, REMOTE_PORT, RST, SYN, WAIT, accept, net, parse_tcp,
        parse_udp, runtime, tcp_segment, udp_datagram,
    };
    use std::net::SocketAddr;

    const REMOTE_SEQ: u32 = 1000;

    /// Serves `stack` on a free loopback port and returns the task. With
    /// `credentials`, the proxy is closed to clients that do not present them.
    async fn start(
        stack: Arc<Stack>,
        credentials: Option<Credentials>,
    ) -> (SocketAddr, tokio::task::JoinHandle<io::Result<()>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        (address, tokio::spawn(serve(listener, stack, credentials)))
    }

    /// Connects to the proxy and performs the method negotiation.
    async fn negotiate(address: SocketAddr) -> TcpStream {
        let mut client = TcpStream::connect(address).await.unwrap();
        client.write_all(&[VERSION, 1, NO_AUTH]).await.unwrap();
        let mut method = [0u8; 2];
        client.read_exact(&mut method).await.unwrap();
        assert_eq!(method, [VERSION, NO_AUTH]);
        client
    }

    /// Reads one ten-byte IPv4 reply and returns its REP code.
    async fn read_reply(client: &mut TcpStream) -> u8 {
        let mut reply = [0u8; 10];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[0], VERSION);
        assert_eq!(reply[3], ATYP_IPV4);
        reply[1]
    }

    #[test]
    fn connect_relays_a_tcp_stream_through_the_tunnel() {
        let (peer, stack_end) = Peer::pair();
        let stack = Arc::new(Stack::spawn(stack_end, net()).unwrap());
        let remote = std::thread::spawn(move || {
            let syn = parse_tcp(&peer.read("SYN"));
            assert_eq!(
                (syn.destination, syn.destination_port),
                (REMOTE, REMOTE_PORT),
                "the proxy connects to the requested target"
            );
            accept(&peer, &syn, REMOTE_SEQ);
            // The client's bytes arrive through the tunnel.
            let ping = parse_tcp(&peer.read("ping"));
            assert_eq!(ping.payload, b"ping");
            assert_eq!(ping.seq, syn.seq.wrapping_add(1));
            peer.write(&tcp_segment(
                REMOTE,
                LOCAL,
                syn.destination_port,
                syn.source_port,
                REMOTE_SEQ.wrapping_add(1),
                ping.seq.wrapping_add(4),
                PSH | ACK,
                b"pong",
            ));
            // The client closes right after reading the reply, so the ACK for
            // `pong` may ride on its FIN. Plain ACKs may also come first.
            let fin = loop {
                let packet = parse_tcp(&peer.read("client FIN"));
                if packet.flags & FIN != 0 {
                    break packet;
                }
                assert_eq!(packet.flags & (SYN | RST), 0);
            };
            assert_eq!(fin.ack, REMOTE_SEQ.wrapping_add(5), "pong was acknowledged");
            peer.write(&tcp_segment(
                REMOTE,
                LOCAL,
                syn.destination_port,
                syn.source_port,
                REMOTE_SEQ.wrapping_add(5),
                fin.seq.wrapping_add(1),
                FIN | ACK,
                b"",
            ));
            let last = parse_tcp(&peer.read("ACK of FIN"));
            assert_ne!(last.flags & (ACK | RST), 0);
        });

        runtime().block_on(async {
            let (address, server) = start(Arc::clone(&stack), None).await;
            let mut client = negotiate(address).await;
            client.write_all(&request(COMMAND_CONNECT)).await.unwrap();
            assert_eq!(read_reply(&mut client).await, Reply::Succeeded as u8);

            client.write_all(b"ping").await.unwrap();
            let mut pong = [0u8; 4];
            tokio::time::timeout(WAIT, client.read_exact(&mut pong))
                .await
                .expect("the reply did not come back")
                .unwrap();
            assert_eq!(&pong, b"pong");

            client.shutdown().await.unwrap();
            // The relay ends once the remote side closes as well.
            let mut byte = [0u8; 1];
            let ended = tokio::time::timeout(WAIT, client.read(&mut byte))
                .await
                .expect("the relay did not close")
                .unwrap();
            assert_eq!(ended, 0);

            server.abort();
        });
        remote.join().unwrap();
    }

    #[test]
    fn associate_relays_datagrams_through_the_tunnel() {
        let (peer, stack_end) = Peer::pair();
        let stack = Arc::new(Stack::spawn(stack_end, net()).unwrap());
        let remote = std::thread::spawn(move || {
            let (source_port, destination_port, payload) = parse_udp(&peer.read("UDP request"));
            assert_eq!(destination_port, 53);
            assert_eq!(payload, b"query");
            peer.write(&udp_datagram(REMOTE, LOCAL, 53, source_port, b"answer"));
        });

        runtime().block_on(async {
            let (address, server) = start(Arc::clone(&stack), None).await;
            let mut client = negotiate(address).await;
            // ASSOCIATE 0.0.0.0:0: the client has no address to announce.
            client
                .write_all(&[VERSION, COMMAND_ASSOCIATE, 0, ATYP_IPV4, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
            let mut reply = [0u8; 10];
            client.read_exact(&mut reply).await.unwrap();
            assert_eq!(reply[1], Reply::Succeeded as u8);
            let relay = SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(reply[4], reply[5], reply[6], reply[7])),
                u16::from_be_bytes([reply[8], reply[9]]),
            );

            // The remote host of a relayed datagram is the real sender.
            let dns = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(REMOTE)), 53);
            let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            udp.send_to(&encode_udp_reply(dns, b"query"), relay)
                .await
                .unwrap();
            let mut buffer = [0u8; 128];
            let (length, from) = tokio::time::timeout(WAIT, udp.recv_from(&mut buffer))
                .await
                .expect("the answer did not come back")
                .unwrap();
            assert_eq!(from, relay, "replies come from the relay's own port");
            assert_eq!(
                parse_udp_request(&buffer[..length]),
                Ok((dns, &b"answer"[..]))
            );

            // Closing the control connection ends the association.
            drop(client);
            server.abort();
        });
        remote.join().unwrap();
    }

    #[test]
    fn bind_is_refused_with_command_not_supported() {
        let (_peer, stack_end) = Peer::pair();
        let stack = Arc::new(Stack::spawn(stack_end, net()).unwrap());
        runtime().block_on(async {
            let (address, server) = start(stack, None).await;
            let mut client = negotiate(address).await;
            client.write_all(&request(COMMAND_BIND)).await.unwrap();
            assert_eq!(
                read_reply(&mut client).await,
                Reply::CommandNotSupported as u8
            );
            server.abort();
        });
    }

    /// The username/password sub-negotiation a client sends, RFC 1929.
    fn presentation(username: &str, password: &str) -> Vec<u8> {
        let mut bytes = vec![SUBNEGOTIATION_VERSION, username.len() as u8];
        bytes.extend_from_slice(username.as_bytes());
        bytes.push(password.len() as u8);
        bytes.extend_from_slice(password.as_bytes());
        bytes
    }

    /// Connects, chooses the username/password method and sends the pair. The
    /// method selection is answered before the pair is sent.
    async fn connect_with_credentials(
        address: SocketAddr,
        username: &str,
        password: &str,
    ) -> TcpStream {
        let mut client = TcpStream::connect(address).await.unwrap();
        client
            .write_all(&[VERSION, 1, USERNAME_PASSWORD])
            .await
            .unwrap();
        let mut choice = [0u8; 2];
        client.read_exact(&mut choice).await.unwrap();
        assert_eq!(choice, [VERSION, USERNAME_PASSWORD]);
        client
            .write_all(&presentation(username, password))
            .await
            .unwrap();
        client
    }

    #[test]
    fn a_closed_proxy_lets_only_the_configured_pair_through() {
        let (_peer, stack_end) = Peer::pair();
        let stack = Arc::new(Stack::spawn(stack_end, net()).unwrap());
        runtime().block_on(async {
            let credentials = Credentials::new("alice".to_owned(), "s3cret".to_owned());
            let (address, server) = start(Arc::clone(&stack), Some(credentials)).await;

            // Asking for no authentication is turned away.
            let mut client = TcpStream::connect(address).await.unwrap();
            client.write_all(&[VERSION, 1, NO_AUTH]).await.unwrap();
            let mut answer = [0u8; 2];
            client.read_exact(&mut answer).await.unwrap();
            assert_eq!(answer, [VERSION, NO_ACCEPTABLE_METHOD]);

            // A wrong password is answered with a failure, then the client is gone.
            let mut client = connect_with_credentials(address, "alice", "wrong").await;
            let mut answer = [0u8; 2];
            client.read_exact(&mut answer).await.unwrap();
            assert_eq!(answer, [SUBNEGOTIATION_VERSION, AUTH_FAILED]);
            let mut byte = [0u8; 1];
            let ended = tokio::time::timeout(WAIT, client.read(&mut byte))
                .await
                .expect("the proxy did not close the connection");
            assert_eq!(ended.unwrap(), 0);

            // The configured pair gets through and the session goes on as on an open proxy.
            let mut client = connect_with_credentials(address, "alice", "s3cret").await;
            let mut answer = [0u8; 2];
            client.read_exact(&mut answer).await.unwrap();
            assert_eq!(answer, [SUBNEGOTIATION_VERSION, AUTH_SUCCEEDED]);
            client.write_all(&request(COMMAND_BIND)).await.unwrap();
            assert_eq!(
                read_reply(&mut client).await,
                Reply::CommandNotSupported as u8
            );

            server.abort();
        });
    }
}
