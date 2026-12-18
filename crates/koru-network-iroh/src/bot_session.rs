// SPDX-License-Identifier: MPL-2.0
//! One ephemeral key per authenticated Bot connection. The account worker
//! submits the public key and retains the account credentials.
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode,
    endpoint::{Connection, PortmapperConfig, presets},
};
use std::{io, time::Duration};

const ALPN: &[u8] = b"koru/compute/seat/2";
const TIMEOUT: Duration = Duration::from_secs(15);

pub struct Dialer {
    endpoint: Endpoint,
    relay: iroh::RelayUrl,
}

impl Dialer {
    /// Use the trusted release configuration. The route reply contains
    /// only an endpoint key and cannot redirect a client to another URL.
    pub async fn new(relay: &str) -> io::Result<Self> {
        let url: iroh::RelayUrl = relay.parse().map_err(|_| io::ErrorKind::InvalidInput)?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let map = RelayMap::try_from_iter([relay]).map_err(|_| io::ErrorKind::InvalidInput)?;
        let endpoint = Endpoint::builder(presets::Minimal)
            .clear_address_lookup()
            .clear_ip_transports()
            .portmapper_config(PortmapperConfig::Disabled)
            .relay_mode(RelayMode::Custom(map))
            .bind()
            .await
            .map_err(|_| io::ErrorKind::NotConnected)?;
        Ok(Self {
            endpoint,
            relay: url,
        })
    }

    pub fn public_key(&self) -> String {
        self.endpoint.id().to_string()
    }

    /// Consume the key even on a lost acknowledgment. A fresh attempt must
    /// go through the account service using the original request ID.
    pub async fn connect(
        self,
        peer: &str,
        request: &str,
        desktop: bool,
        selector: &str,
    ) -> io::Result<Carrier> {
        let id: EndpointId = peer.parse().map_err(|_| io::ErrorKind::InvalidInput)?;
        if id == self.endpoint.id() || id.to_string() != peer {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let addr = EndpointAddr::new(id).with_relay_url(self.relay.clone());
        tokio::time::timeout(TIMEOUT, self.open(addr, request, desktop, selector))
            .await
            .map_err(|_| io::ErrorKind::TimedOut)?
    }

    async fn open(
        self,
        addr: EndpointAddr,
        request: &str,
        desktop: bool,
        selector: &str,
    ) -> io::Result<Carrier> {
        if request.len() != 36
            || !request.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
                }
            })
            || !selector.starts_with("m1.")
            || selector.len() > 800
            || !selector
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.')
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let peer = addr.id;
        let link = self
            .endpoint
            .connect(addr, ALPN)
            .await
            .map_err(|_| io::ErrorKind::NotConnected)?;
        if link.remote_id() != peer || link.alpn() != ALPN {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let (mut tx, mut rx) = link
            .open_bi()
            .await
            .map_err(|_| io::ErrorKind::NotConnected)?;
        let mode = if desktop { "resident" } else { "light" };
        tx.write_all(format!("{request} {mode} {selector}").as_bytes())
            .await
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        tx.finish().map_err(|_| io::ErrorKind::BrokenPipe)?;
        if !matches!(rx.read_to_end(16).await.as_deref(), Ok(b"admitted")) {
            link.close(0u32.into(), b"refused");
            self.endpoint.close().await;
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let (send, recv) = link
            .open_bi()
            .await
            .map_err(|_| io::ErrorKind::NotConnected)?;
        Ok(Carrier {
            endpoint: self.endpoint,
            link,
            send,
            recv,
        })
    }
}

/// Carry the existing encrypted guest protocol through a bounded duplex
/// pipe. Losing the pipe detaches without issuing a shutdown receipt.
pub struct Carrier {
    endpoint: Endpoint,
    link: Connection,
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
}
impl Carrier {
    /// The provider-specific challenge parser validates links. Only a
    /// provider requiring a pasted code receives a single response.
    pub async fn sign_in(
        mut self,
        writer: impl tokio::io::AsyncWrite + Unpin,
        code: Option<impl tokio::io::AsyncRead + Unpin>,
    ) -> io::Result<()> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt};
        self.send
            .write_all(&[1])
            .await
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        let mut writer = writer;
        let mut input = self.recv.take(32769);
        let respond = async {
            if let Some(reader) = code {
                let mut line = Vec::new();
                tokio::io::BufReader::new(reader.take(514))
                    .read_until(b'\n', &mut line)
                    .await?;
                if !line.ends_with(b"\n") || line.len() > 513 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                self.send
                    .write_all(&line)
                    .await
                    .map_err(|_| io::ErrorKind::BrokenPipe)?;
                self.send.finish().map_err(|_| io::ErrorKind::BrokenPipe)?;
            }
            std::future::pending::<io::Result<u64>>().await
        };
        let bytes = tokio::time::timeout(Duration::from_secs(350), async {
            tokio::select! {
                result=respond=>result,
                result=tokio::io::copy(&mut input,&mut writer)=>result,
            }
        })
        .await
        .map_err(|_| io::ErrorKind::TimedOut)??;
        self.link.close(0u32.into(), b"done");
        self.endpoint.close().await;
        if bytes == 0 || bytes > 32768 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    pub async fn forward(
        self,
        mut reader: impl tokio::io::AsyncRead + Unpin,
        mut writer: impl tokio::io::AsyncWrite + Unpin,
    ) -> io::Result<()> {
        let Self {
            endpoint,
            link,
            mut send,
            mut recv,
        } = self;
        let result = tokio::select! {
            sent=tokio::io::copy(&mut reader,&mut send)=>sent.map(|_|()),
            received=tokio::io::copy(&mut recv,&mut writer)=>received.map(|_|()),
            _=link.closed()=>Err(io::ErrorKind::ConnectionAborted.into())
        };
        let result = match result {
            Ok(()) => tokio::time::timeout(Duration::from_secs(16), async {
                let mut receipt = link
                    .accept_uni()
                    .await
                    .map_err(|_| io::ErrorKind::ConnectionAborted)?;
                if matches!(receipt.read_to_end(8).await.as_deref(), Ok(b"closed")) {
                    Ok(())
                } else {
                    Err(io::ErrorKind::InvalidData.into())
                }
            })
            .await
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into())),
            err => err,
        };
        link.close(0u32.into(), b"detach");
        endpoint.close().await;
        result
    }
}

#[cfg(test)]
mod tests;
