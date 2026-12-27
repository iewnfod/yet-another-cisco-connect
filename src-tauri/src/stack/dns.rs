//! DNS queries carried over the tunnel by a stack UDP socket.
//!
//! The host resolver is not used: names handed to the proxy usually exist
//! only inside the VPN, so they are asked from the DNS servers the gateway
//! assigned.

use std::{
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use hickory_proto::{
    op::{Message, MessageType, OpCode, Query, ResponseCode},
    rr::{Name, RData, RecordType},
};
use tokio::time::timeout;

use super::{Stack, StackUdpSocket};

/// Time one DNS server gets to answer.
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const DNS_PORT: u16 = 53;
const RESPONSE_BUFFER: usize = 4096;

/// Resolves `host` through the given DNS servers, in order.
///
/// A server that denies the name ends the search; asking another server
/// cannot change that answer.
pub async fn resolve(
    stack: &Stack,
    servers: &[Ipv4Addr],
    host: &str,
) -> std::io::Result<Vec<Ipv4Addr>> {
    let invalid = |reason| std::io::Error::new(std::io::ErrorKind::InvalidInput, reason);
    let name = Name::from_utf8(host).map_err(|_| invalid("not a valid host name"))?;
    let id = message_id();
    let mut query = Message::new(id, MessageType::Query, OpCode::Query);
    query.metadata.recursion_desired = true;
    query.add_query(Query::query(name, RecordType::A));
    let query = query
        .to_vec()
        .map_err(|_| invalid("could not encode the DNS query"))?;

    for server in servers {
        let socket = stack.open_udp()?;
        match ask(
            &socket,
            SocketAddr::new((*server).into(), DNS_PORT),
            id,
            &query,
        )
        .await
        {
            Outcome::Addresses(addresses) if !addresses.is_empty() => return Ok(addresses),
            // An empty answer is a definite "no such address".
            Outcome::Addresses(_) | Outcome::Negative => break,
            Outcome::Unreachable => continue,
            Outcome::Unrelated => {}
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("name resolution failed for {host}"),
    ))
}

/// Transaction IDs only need to be unpredictable enough to discard stray
/// datagrams; `uuid` already provides randomness without another dependency.
fn message_id() -> u16 {
    let bytes = uuid::Uuid::new_v4().into_bytes();
    u16::from_be_bytes([bytes[0], bytes[1]])
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Addresses(Vec<Ipv4Addr>),
    Negative,
    Unreachable,
    /// Not a response to the pending query.
    Unrelated,
}

/// Sends the query and waits for the matching response.
async fn ask(socket: &StackUdpSocket, server: SocketAddr, id: u16, query: &[u8]) -> Outcome {
    if socket.send_to(query, server).await.is_err() {
        return Outcome::Unreachable;
    }
    let deadline = tokio::time::Instant::now() + QUERY_TIMEOUT;
    let mut buffer = [0u8; RESPONSE_BUFFER];
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Outcome::Unreachable;
        }
        let received = timeout(remaining, socket.recv_from(&mut buffer)).await;
        let Ok(Ok((length, _source))) = received else {
            return Outcome::Unreachable;
        };
        match parse_response(&buffer[..length], id) {
            // A late or unrelated datagram is ignored; the wait continues.
            Outcome::Unrelated => continue,
            outcome => return outcome,
        }
    }
}

fn parse_response(bytes: &[u8], id: u16) -> Outcome {
    let Ok(message) = Message::from_vec(bytes) else {
        return Outcome::Unrelated;
    };
    if message.metadata.id != id || message.metadata.message_type != MessageType::Response {
        return Outcome::Unrelated;
    }
    match message.metadata.response_code {
        ResponseCode::NoError => {}
        ResponseCode::NXDomain => return Outcome::Negative,
        _ => return Outcome::Unreachable,
    }
    Outcome::Addresses(
        message
            .answers
            .iter()
            .filter_map(|record| match &record.data {
                RData::A(address) => Some(address.0),
                _ => None,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::rr::{Record, rdata::A};

    const ID: u16 = 9;
    /// Lifetime given to the records of a synthetic answer.
    const TTL: u32 = 300;

    fn response(code: ResponseCode, addresses: &[Ipv4Addr]) -> Vec<u8> {
        let name = Name::from_utf8("host.example").unwrap();
        let mut message = Message::new(ID, MessageType::Response, OpCode::Query);
        message.metadata.response_code = code;
        for address in addresses {
            message.add_answer(Record::from_rdata(name.clone(), TTL, RData::A(A(*address))));
        }
        message.to_vec().unwrap()
    }

    #[test]
    fn query_asks_for_the_address_records_of_the_host() {
        let name = Name::from_utf8("host.example").unwrap();
        let mut query = Message::new(7, MessageType::Query, OpCode::Query);
        query.metadata.recursion_desired = true;
        query.add_query(Query::query(name, RecordType::A));
        let query = Message::from_vec(&query.to_vec().unwrap()).unwrap();

        assert_eq!(query.metadata.id, 7);
        assert!(query.metadata.recursion_desired);
        assert_eq!(query.queries.len(), 1);
        assert_eq!(query.queries[0].query_type, RecordType::A);
    }

    #[test]
    fn addresses_are_read_from_matching_responses() {
        let bytes = response(
            ResponseCode::NoError,
            &[Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(10, 0, 0, 2)],
        );
        assert_eq!(
            parse_response(&bytes, ID),
            Outcome::Addresses(vec![Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(10, 0, 0, 2)])
        );
    }

    #[test]
    fn responses_for_other_transactions_are_ignored() {
        let bytes = response(ResponseCode::NoError, &[Ipv4Addr::LOCALHOST]);
        assert_eq!(parse_response(&bytes, ID + 1), Outcome::Unrelated);
        assert_eq!(parse_response(b"not dns", ID), Outcome::Unrelated);
    }

    #[test]
    fn denial_and_failure_are_told_apart() {
        let denied = response(ResponseCode::NXDomain, &[]);
        assert_eq!(parse_response(&denied, ID), Outcome::Negative);
        let failed = response(ResponseCode::ServFail, &[]);
        assert_eq!(parse_response(&failed, ID), Outcome::Unreachable);
    }
}
