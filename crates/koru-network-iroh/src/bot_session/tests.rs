// SPDX-License-Identifier: MPL-2.0
use super::*;

async fn local() -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .clear_ip_transports()
        .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .relay_mode(RelayMode::Disabled)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .unwrap()
}

#[tokio::test]
async fn login_delivers_a_challenge_before_waiting_for_the_single_code() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let server = local().await;
    let d = Dialer {
        endpoint: local().await,
        relay: "https://unused.invalid/".parse().unwrap(),
    };
    let request = uuid::Uuid::new_v4().to_string();
    let remote = async {
        let c = server.accept().await.unwrap().await.unwrap();
        let (mut tx, mut rx) = c.accept_bi().await.unwrap();
        rx.read_to_end(128).await.unwrap();
        tx.write_all(b"admitted").await.unwrap();
        tx.finish().unwrap();
        let (mut tx, mut rx) = c.accept_bi().await.unwrap();
        let mut tag = [0];
        rx.read_exact(&mut tag).await.unwrap();
        assert_eq!(tag, [1]);
        tx.write_all(b"challenge").await.unwrap();
        assert_eq!(
            rx.read_to_end(513).await.unwrap(),
            b"0123456789abcdefghij\n"
        );
        tx.write_all(b"KORU_SIGNED_IN\n").await.unwrap();
        tx.finish().unwrap();
        c.closed().await;
    };
    let client = async {
        let carrier = d
            .open(server.addr(), &request, false, "m1.fixture")
            .await
            .unwrap();
        let (mut ui, pipe) = tokio::io::duplex(128);
        let (code, output) = tokio::io::split(pipe);
        let task = tokio::spawn(carrier.sign_in(output, Some(code)));
        let mut challenge = [0; 9];
        ui.read_exact(&mut challenge).await.unwrap();
        assert_eq!(&challenge, b"challenge");
        ui.write_all(b"0123456789abcdefghij\nignored\n")
            .await
            .unwrap();
        let mut response = Vec::new();
        ui.read_to_end(&mut response).await.unwrap();
        assert_eq!(&response, b"KORU_SIGNED_IN\n");
        task.await.unwrap().unwrap();
    };
    tokio::time::timeout(TIMEOUT, async { tokio::join!(remote, client) })
        .await
        .unwrap();
}

#[tokio::test]
async fn client_uses_new_key_and_requires_admission_before_forwarding() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    assert!(Dialer::new("http://insecure.invalid").await.is_err());
    let server = local().await;
    let request = uuid::Uuid::new_v4().to_string();
    let mut last = None;
    for (accept, closed) in [(false, false), (true, false), (true, true)] {
        let d = Dialer {
            endpoint: local().await,
            relay: "https://unused.invalid/".parse().unwrap(),
        };
        let public = d.public_key();
        assert_ne!(last.replace(public.clone()), Some(public.clone()));
        let remote = async {
            let c = server.accept().await.unwrap().await.unwrap();
            assert_eq!(c.remote_id().to_string(), public);
            let (mut tx, mut rx) = c.accept_bi().await.unwrap();
            assert_eq!(
                rx.read_to_end(128).await.unwrap(),
                format!("{request} light m1.fixture").as_bytes()
            );
            tx.write_all(if accept { b"admitted" } else { b"refused" })
                .await
                .unwrap();
            tx.finish().unwrap();
            if accept {
                let (mut tx, mut rx) = c.accept_bi().await.unwrap();
                let mut buf = [0; 4];
                rx.read_exact(&mut buf).await.unwrap();
                assert_eq!(&buf, b"ping");
                tx.write_all(b"pong").await.unwrap();
                tx.finish().unwrap();
                let mut receipt = c.open_uni().await.unwrap();
                receipt
                    .write_all(if closed { b"closed" } else { b"pending" })
                    .await
                    .unwrap();
                receipt.finish().unwrap();
            }
            c.closed().await;
        };
        let client = async {
            let result = d.open(server.addr(), &request, false, "m1.fixture").await;
            assert_eq!(result.is_ok(), accept);
            if let Ok(carrier) = result {
                let (mut client, pipe) = tokio::io::duplex(64);
                let (r, w) = tokio::io::split(pipe);
                let task = tokio::spawn(carrier.forward(r, w));
                client.write_all(b"ping").await.unwrap();
                let mut data = [0; 4];
                client.read_exact(&mut data).await.unwrap();
                assert_eq!(&data, b"pong");
                drop(client);
                assert_eq!(task.await.unwrap().is_ok(), closed);
            }
        };
        tokio::time::timeout(TIMEOUT, async { tokio::join!(remote, client) })
            .await
            .unwrap();
    }
}
