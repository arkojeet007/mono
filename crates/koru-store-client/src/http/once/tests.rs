// SPDX-License-Identifier: MPL-2.0

//! The pinned send against counting gateways (web clipper PLAN, Increment 4,
//! *The send*). Each gateway counts the requests it read whole, so "the
//! replacement receives zero bodies" is a number and not an inference.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::super::{Client, Discovery};
use super::{OnceError, Pin, Unsent};

/// What a gateway does with each request, in order; the last repeats.
#[derive(Clone, Copy)]
enum Reply {
    Ok,
    Unauthorized,
    /// Read the request whole, then close without answering.
    Hangs,
    /// Read the request whole, then answer nothing for this long.
    Stalls(Duration),
    /// The Trash route's refusal for a page already in Trash.
    InTrash,
}

struct Gateway {
    port: u16,
    bodies: Arc<AtomicUsize>,
}

impl Gateway {
    fn bodies(&self) -> usize {
        self.bodies.load(Ordering::SeqCst)
    }
}

fn read_request(stream: &mut TcpStream) -> bool {
    let mut request = Vec::new();
    let mut chunk = [0_u8; 4096];
    let head_end = loop {
        if let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return false,
            Ok(read) => request.extend_from_slice(&chunk[..read]),
        }
    };
    let head = String::from_utf8_lossy(&request[..head_end]).to_ascii_lowercase();
    let length: usize = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0);
    while request.len() < head_end + length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return false,
            Ok(read) => request.extend_from_slice(&chunk[..read]),
        }
    }
    true
}

fn gateway(replies: Vec<Reply>) -> Gateway {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&bodies);
    // Left running when the test ends: blocked in `accept`, it holds nothing.
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { continue };
            if !read_request(&mut stream) {
                continue;
            }
            counted.fetch_add(1, Ordering::SeqCst);
            let reply = replies[index.min(replies.len() - 1)];
            let (status, body) = match reply {
                Reply::Ok => ("200 OK", r#"{"answer":"stored"}"#),
                Reply::Unauthorized => (
                    "401 Unauthorized",
                    r#"{"code":"unauthorized","message":"rejected"}"#,
                ),
                Reply::InTrash => (
                    "409 Conflict",
                    r#"{"code":"document_in_trash","message":"the page is already in Trash"}"#,
                ),
                Reply::Hangs => continue,
                Reply::Stalls(wait) => {
                    std::thread::sleep(wait);
                    continue;
                }
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    Gateway { port, bodies }
}

fn discovery(port: u16, token: &str, expires_at_millis: i64) -> Discovery {
    Discovery {
        port,
        token: token.to_owned(),
        expires_at_millis,
    }
}

fn pin(port: u16, budget: Duration) -> Pin {
    Pin {
        port,
        deadline: Instant::now() + budget,
    }
}

fn send(
    client: &Client,
    pin: Pin,
    renew_by: Option<super::RenewBy<'_>>,
) -> Result<serde_json::Value, OnceError> {
    client.post_public_json_once(
        "/v1/workspaces/w/documents/import",
        &serde_json::json!({"documents": []}),
        pin,
        renew_by,
    )
}

const BUDGET: Duration = Duration::from_secs(30);
/// A credential long past its expiry: renewal is due before the first send.
const EXPIRED: i64 = 1;

#[test]
fn an_endpoint_changed_by_the_pre_send_renewal_sends_nothing_to_either() {
    let first = gateway(vec![Reply::Ok]);
    let replacement = gateway(vec![Reply::Ok]);
    let client = Client::new(discovery(first.port, "old", EXPIRED));
    let renewed_to = replacement.port;
    let renew = move |_deadline: Instant| Ok(discovery(renewed_to, "new", i64::MAX));

    let outcome = send(&client, pin(first.port, BUDGET), Some(&renew));

    assert!(matches!(
        outcome,
        Err(OnceError::Unsent(Unsent::EndpointMoved))
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((first.bodies(), replacement.bodies()), (0, 0));
}

#[test]
fn an_endpoint_changed_after_a_401_sends_nothing_to_the_replacement() {
    let first = gateway(vec![Reply::Unauthorized]);
    let replacement = gateway(vec![Reply::Ok]);
    let client = Client::new(discovery(first.port, "rejected", i64::MAX));
    let renewed_to = replacement.port;
    let renew = move |_deadline: Instant| Ok(discovery(renewed_to, "new", i64::MAX));

    let outcome = send(&client, pin(first.port, BUDGET), Some(&renew));

    assert!(matches!(
        outcome,
        Err(OnceError::Unsent(Unsent::EndpointMoved))
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((first.bodies(), replacement.bodies()), (1, 0));
}

#[test]
fn a_renewed_credential_on_the_same_endpoint_is_sent_once_more() {
    let only = gateway(vec![Reply::Unauthorized, Reply::Ok]);
    let client = Client::new(discovery(only.port, "rejected", i64::MAX));
    let port = only.port;
    let renewals = AtomicUsize::new(0);
    let renew = |_deadline: Instant| {
        renewals.fetch_add(1, Ordering::SeqCst);
        Ok(discovery(port, "renewed", i64::MAX))
    };

    let outcome = send(&client, pin(only.port, BUDGET), Some(&renew));

    assert_eq!(outcome.unwrap(), serde_json::json!({"answer": "stored"}));
    assert_eq!((only.bodies(), renewals.load(Ordering::SeqCst)), (2, 1));
}

#[test]
fn a_rejection_with_no_bounded_renewal_is_the_answer() {
    let only = gateway(vec![Reply::Unauthorized]);
    let client = Client::new(discovery(only.port, "rejected", i64::MAX));

    let outcome = send(&client, pin(only.port, BUDGET), None);

    assert!(matches!(outcome, Err(OnceError::Refused(failure)) if failure.status == 401));
    assert_eq!(only.bodies(), 1);
}

/// The renewal stands in for `koru_api_discovery::connect_to_by` on a gateway
/// that accepted and never greeted: it waits only as long as the deadline it
/// is given. Had it overrun and come back, it would name the replacement.
#[test]
fn a_stalled_greeting_during_renewal_with_100_ms_left_answers_in_time_and_sends_nothing_later() {
    let first = gateway(vec![Reply::Ok]);
    let replacement = gateway(vec![Reply::Ok]);
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_port = silent.local_addr().unwrap().port();
    let client = Client::new(discovery(first.port, "old", EXPIRED));
    let renewed_to = replacement.port;
    let renew = move |deadline: Instant| {
        let mut stream = TcpStream::connect(("127.0.0.1", silent_port)).unwrap();
        let left = deadline.saturating_duration_since(Instant::now());
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .unwrap();
        let mut greeting = [0_u8; 1];
        match stream.read(&mut greeting) {
            Ok(1) => Ok(discovery(renewed_to, "new", i64::MAX)),
            _ => Err(koru_store_core::errors::Error::new(
                koru_store_core::Code::StoreUnreachable,
                "the gateway did not greet in time",
            )),
        }
    };
    let started = Instant::now();

    let outcome = send(
        &client,
        pin(first.port, Duration::from_millis(100)),
        Some(&renew),
    );

    let took = started.elapsed();
    assert!(matches!(
        outcome,
        Err(OnceError::Unsent(Unsent::Renewal(_)))
    ));
    // The 100 ms it was given, with the room a loaded machine needs, as the
    // other deadline tests allow; far inside any wait that was not cut.
    assert!(took < Duration::from_millis(600), "took {took:?}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!((first.bodies(), replacement.bodies()), (0, 0));
    drop(silent);
}

#[test]
fn a_connection_dropped_after_sending_may_have_been_sent_and_is_not_sent_again() {
    let only = gateway(vec![Reply::Hangs]);
    let client = Client::new(discovery(only.port, "token", i64::MAX));
    let port = only.port;
    let renew = move |_deadline: Instant| Ok(discovery(port, "renewed", i64::MAX));

    let outcome = send(&client, pin(only.port, BUDGET), Some(&renew));

    assert!(matches!(outcome, Err(OnceError::MayHaveBeenSent(_))));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(only.bodies(), 1);
}

#[test]
fn no_answer_within_the_budget_may_have_been_sent_and_returns_by_the_deadline() {
    let only = gateway(vec![Reply::Stalls(Duration::from_secs(5))]);
    let client = Client::new(discovery(only.port, "token", i64::MAX));
    let started = Instant::now();

    let outcome = send(&client, pin(only.port, Duration::from_millis(300)), None);

    let took = started.elapsed();
    assert!(matches!(outcome, Err(OnceError::MayHaveBeenSent(_))));
    assert!(took < Duration::from_millis(1_000), "took {took:?}");
    assert_eq!(only.bodies(), 1);
}

#[test]
fn a_port_nobody_listens_on_sent_nothing() {
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let client = Client::new(discovery(port, "token", i64::MAX));

    let outcome = send(&client, pin(port, BUDGET), None);

    assert!(matches!(
        outcome,
        Err(OnceError::Unsent(Unsent::Unreachable(_)))
    ));
}

#[test]
fn a_spent_budget_sends_nothing() {
    let only = gateway(vec![Reply::Ok]);
    let client = Client::new(discovery(only.port, "token", i64::MAX));
    let spent = Pin {
        port: only.port,
        deadline: Instant::now(),
    };

    let outcome = send(&client, spent, None);

    assert!(matches!(
        outcome,
        Err(OnceError::Unsent(Unsent::BudgetSpent))
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(only.bodies(), 0);
}

#[test]
fn a_pin_that_is_not_the_endpoint_sends_nothing() {
    let only = gateway(vec![Reply::Ok]);
    let other = gateway(vec![Reply::Ok]);
    let client = Client::new(discovery(other.port, "token", i64::MAX));

    let outcome = send(&client, pin(only.port, BUDGET), None);

    assert!(matches!(
        outcome,
        Err(OnceError::Unsent(Unsent::EndpointMoved))
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((only.bodies(), other.bodies()), (0, 0));
}

/// Undo's call (Increment 6): the same pinned send, and an answer with
/// nothing to read.
mod trash {
    use super::*;
    use koru_store_core::ids::{DocumentId, WorkspaceId};

    fn trash(client: &Client, pin: Pin) -> Result<(), OnceError> {
        client.trash_document_once(WorkspaceId::new(), DocumentId::new(), pin, None)
    }

    #[test]
    fn done_is_done() {
        let only = gateway(vec![Reply::Ok]);
        let client = Client::new(discovery(only.port, "token", i64::MAX));
        assert!(trash(&client, pin(only.port, BUDGET)).is_ok());
        assert_eq!(only.bodies(), 1);
    }

    #[test]
    fn a_refusal_carries_its_code() {
        let only = gateway(vec![Reply::InTrash]);
        let client = Client::new(discovery(only.port, "token", i64::MAX));
        match trash(&client, pin(only.port, BUDGET)) {
            Err(OnceError::Refused(failure)) => assert_eq!(failure.code, "document_in_trash"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn another_endpoint_is_sent_nothing() {
        let only = gateway(vec![Reply::Ok]);
        let client = Client::new(discovery(only.port, "token", i64::MAX));
        let outcome = trash(&client, pin(only.port.wrapping_add(1), BUDGET));
        assert!(matches!(
            outcome,
            Err(OnceError::Unsent(Unsent::EndpointMoved))
        ));
        assert_eq!(only.bodies(), 0);
    }

    #[test]
    fn no_answer_may_have_been_sent_and_is_not_sent_again() {
        let only = gateway(vec![Reply::Hangs]);
        let client = Client::new(discovery(only.port, "token", i64::MAX));
        assert!(matches!(
            trash(&client, pin(only.port, BUDGET)),
            Err(OnceError::MayHaveBeenSent(_))
        ));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(only.bodies(), 1);
    }
}
