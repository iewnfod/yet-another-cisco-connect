//! Stack behaviour, observed from OpenConnect's end of the socketpair.
//! `crate::testsupport` plays the remote network.

use std::{
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    thread,
};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::{Stack, StackNet};
use crate::testsupport::{
    ACK, FIN, LOCAL, Peer, REMOTE, REMOTE_PORT, RST, SYN, WAIT, accept, ipv4, net, parse_tcp,
    parse_udp, runtime, send_and_await_ack, target, tcp_segment, udp_datagram,
};

#[test]
fn tcp_connection_carries_data_in_both_directions() {
    let (peer, stack_end) = Peer::pair();
    let stack = Stack::spawn(stack_end, net()).unwrap();
    let remote = thread::spawn(move || {
        let syn = parse_tcp(&peer.read("SYN"));
        assert_eq!(
            (syn.source, syn.destination, syn.destination_port),
            (LOCAL, REMOTE, REMOTE_PORT)
        );
        assert_ne!(syn.flags & SYN, 0);
        let server = 1000u32;
        // The SYN-ACK consumes one sequence number: data starts at `server + 1`.
        accept(&peer, &syn, server);
        send_and_await_ack(
            &peer,
            &syn,
            server.wrapping_add(1),
            syn.seq.wrapping_add(1),
            b"hello",
        );
        let reply = parse_tcp(&peer.read("application reply"));
        assert_eq!(reply.payload, b"reply");
        assert_eq!(
            reply.ack,
            server.wrapping_add(1 + 5),
            "the stack acknowledged the data"
        );

        peer.write(&tcp_segment(
            REMOTE,
            LOCAL,
            syn.destination_port,
            syn.source_port,
            server.wrapping_add(6),
            reply.seq.wrapping_add(5),
            FIN | ACK,
            b"",
        ));
        let last = parse_tcp(&peer.read("ACK of FIN"));
        assert_ne!(last.flags & (ACK | RST), 0);
    });

    runtime().block_on(async {
        let mut stream = tokio::time::timeout(WAIT, stack.connect(target()).unwrap())
            .await
            .expect("connect did not finish")
            .expect("connect failed");

        let mut hello = [0u8; 5];
        tokio::time::timeout(WAIT, stream.read_exact(&mut hello))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&hello, b"hello");

        tokio::time::timeout(WAIT, stream.write_all(b"reply"))
            .await
            .unwrap()
            .unwrap();

        let mut byte = [0u8; 1];
        let eof = tokio::time::timeout(WAIT, stream.read(&mut byte))
            .await
            .expect("FIN did not arrive")
            .unwrap();
        assert_eq!(eof, 0, "the peer's FIN should end the stream");
    });
    remote.join().unwrap();
}

#[test]
fn a_refused_handshake_fails_the_connect() {
    let (peer, stack_end) = Peer::pair();
    let stack = Stack::spawn(stack_end, net()).unwrap();
    let remote = thread::spawn(move || {
        let syn = parse_tcp(&peer.read("SYN"));
        peer.write(&tcp_segment(
            REMOTE,
            LOCAL,
            syn.destination_port,
            syn.source_port,
            0,
            syn.seq.wrapping_add(1),
            RST | ACK,
            b"",
        ));
    });

    let error = runtime().block_on(async {
        tokio::time::timeout(WAIT, stack.connect(target()).unwrap())
            .await
            .expect("connect did not finish")
            .unwrap_err()
    });
    assert_eq!(error.kind(), ErrorKind::ConnectionRefused);
    remote.join().unwrap();
}

#[test]
fn a_reset_connection_reports_an_error_instead_of_a_clean_end() {
    let (peer, stack_end) = Peer::pair();
    let stack = Stack::spawn(stack_end, net()).unwrap();
    let remote = thread::spawn(move || {
        let syn = parse_tcp(&peer.read("SYN"));
        let server = 1000u32;
        accept(&peer, &syn, server);
        peer.write(&tcp_segment(
            REMOTE,
            LOCAL,
            syn.destination_port,
            syn.source_port,
            // A reset is only honoured when its sequence number is the next expected one.
            server.wrapping_add(1),
            syn.seq.wrapping_add(1),
            RST | ACK,
            b"",
        ));
    });

    runtime().block_on(async {
        let mut stream = tokio::time::timeout(WAIT, stack.connect(target()).unwrap())
            .await
            .expect("connect did not finish")
            .unwrap();
        let mut byte = [0u8; 1];
        let error = tokio::time::timeout(WAIT, stream.read(&mut byte))
            .await
            .expect("the reset did not reach the stream")
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ConnectionReset);
    });
    remote.join().unwrap();
}

#[test]
fn udp_datagrams_travel_in_both_directions() {
    let (peer, stack_end) = Peer::pair();
    let stack = Stack::spawn(stack_end, net()).unwrap();
    let remote = thread::spawn(move || {
        let (source_port, destination_port, payload) = parse_udp(&peer.read("UDP query"));
        assert_eq!(destination_port, 53);
        assert_eq!(payload, b"query");
        peer.write(&udp_datagram(REMOTE, LOCAL, 53, source_port, b"answer"));
    });

    runtime().block_on(async {
        let socket = stack.open_udp().unwrap();
        let dns = SocketAddr::new(ipv4(REMOTE), 53);
        assert_eq!(socket.send_to(b"query", dns).await.unwrap(), 5);
        let mut buffer = [0u8; 64];
        let (length, source) = tokio::time::timeout(WAIT, socket.recv_from(&mut buffer))
            .await
            .expect("the answer did not arrive")
            .unwrap();
        assert_eq!((&buffer[..length], source), (&b"answer"[..], dns));
    });
    remote.join().unwrap();
}

#[test]
fn closing_the_stack_fails_pending_operations() {
    let (_peer, stack_end) = Peer::pair();
    let stack = Stack::spawn(stack_end, net()).unwrap();
    runtime().block_on(async {
        let connect = stack.connect(target()).unwrap();
        stack.close();
        let error = connect.await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotConnected);
        // Commands sent after the close are refused instead of being queued.
        let error = stack.open_udp().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotConnected);
    });
}

#[test]
fn ipv6_targets_are_rejected_before_reaching_the_loop() {
    let (_peer, stack_end) = Peer::pair();
    let stack = Stack::spawn(stack_end, net()).unwrap();
    let target = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), REMOTE_PORT);
    let error = stack.connect(target).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

#[test]
fn network_parameters_are_derived_from_the_gateway_report() {
    let dns = vec![
        "10.9.0.1".to_owned(),
        "fd00::1".to_owned(),
        "not-an-address".to_owned(),
    ];
    let net = StackNet::new("10.9.0.2", "255.255.255.0", None, 1400, &dns).unwrap();
    assert_eq!(net.prefix, 24);
    assert_eq!(net.gateway, Ipv4Addr::from(REMOTE));
    assert_eq!(net.mtu, 1400);
    assert_eq!(net.dns, vec![Ipv4Addr::from(REMOTE)]);

    let net = StackNet::new("10.9.0.2", "0.0.0.0", Some("10.9.0.254"), 100, &[]).unwrap();
    assert_eq!((net.prefix, net.mtu), (24, 1400));

    let net = StackNet::new("10.9.0.2", "255.255.255.255", None, 9000, &[]).unwrap();
    assert_eq!((net.prefix, net.mtu), (32, 1500));

    for (netmask, gateway) in [("255.0.255.0", None), ("255.255.255.0", Some("gateway"))] {
        assert!(
            StackNet::new("10.9.0.2", netmask, gateway, 1400, &[]).is_err(),
            "`{netmask}` / `{gateway:?}` should be rejected"
        );
    }
    assert!(StackNet::new("0.0.0.0", "255.255.255.0", None, 1400, &[]).is_err());
}
