// SPDX-License-Identifier: MPL-2.0
//! Native Pool-mode iroh carrier, tagged `P`/`D`/`R`/`E`/`O`/`C` display/RPC
//! multiplexer, and native `koru.exe --local-bot-desktop` RFB viewer relay.
//!
//! Replaces both `cloud_peer.exe` and `computer.py` in-process while staying
//! byte-for-byte wire-compatible with live Koru Cloud Pods:
//! - Outer QUIC (`koru/compute/seat/2`) via `koru_network_iroh::bot_session::Dialer`
//!   + `Carrier::forward` (which awaits the authenticated `b"closed"` uni-stream
//!   receipt on clean shutdown).
//! - Inner QUIC (`koru/local-computer-preview/1`) tunneled as 2-byte big-endian
//!   length-prefixed UDP datagrams over the outer bi-stream, carrying:
//!   - bi-stream 1: control challenge/echo + ping
//!   - bi-stream 2: 8-byte VNC password (or `LightVM1`) followed by 5-byte
//!     tagged `P`/`D`/`R`/`E`/`O`/`C` frames
//!   - bi-stream 3: `b"C"` prefix followed by newline-delimited chat JSONL.

use super::{
    Operation, authorize,
    protocol::{hex_encode, random_bytes},
};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode,
    endpoint::{Connection, PortmapperConfig, RecvStream, SendStream, presets},
};
use koru_agent_wire::{AccountOperationResult, BotSessionIntent};
use koru_network_iroh::bot_session::Dialer;
use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpListener, UdpSocket},
    process::Command,
    sync::{Mutex, Notify, oneshot},
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;

pub(crate) const INNER_ALPN: &[u8] = b"koru/local-computer-preview/1";
const MODE_RESIDENT: u8 = 6;
const MAX_DISPLAY_FRAME: usize = 65_536;
const MAX_RPC_FRAME: usize = 1_048_584; // 8-byte serial + 1 MiB body

/// Build the optional `<name_hex>[ <avatar>]` suffix passed on stdin to
/// `koru.exe --local-bot-desktop`, matching `computer.py:viewer_identity` and
/// `apps/koru/src/cloud_desktop/ticket.rs:ticket`.
pub fn viewer_identity(name: &str, avatar: Option<u8>) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(96)
        .collect();
    if cleaned.is_empty() {
        return String::new();
    }
    let hex = hex_encode(cleaned.as_bytes());
    match avatar {
        Some(face) => format!(" {hex} {face}"),
        None => format!(" {hex}"),
    }
}

/// Compute the RPC timeout for a given command and 1-based serial number,
/// matching `computer.py:Computer.rpc`.
pub fn rpc_timeout(serial: u64, data: &[u8], boot_remaining: Option<Duration>) -> Duration {
    if serial == 1 {
        return boot_remaining.unwrap_or(Duration::from_secs(8));
    }
    let verb = data.split(|&b| b == b' ').next().unwrap_or(data);
    if matches!(
        verb,
        b"stop?" | b"part1" | b"stage1" | b"activate1" | b"export1" | b"read1" | b"continue1"
    ) {
        return Duration::from_secs(20);
    }
    if data == b"fixture-recycle" {
        return Duration::from_secs(12);
    }
    Duration::from_secs(2)
}

/// Write a single 5-byte-framed message `[tag, len_be32, payload]`.
pub async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    tag: u8,
    data: &[u8],
) -> io::Result<()> {
    let mut header = [0u8; 5];
    header[0] = tag;
    header[1..5].copy_from_slice(&(data.len() as u32).to_be_bytes());
    writer.write_all(&header).await?;
    if !data.is_empty() {
        writer.write_all(data).await?;
    }
    writer.flush().await
}

/// Pending single RPC reply slot.
struct PendingRpc {
    serial: u64,
    tx: oneshot::Sender<Vec<u8>>,
}

/// Active RFB display sink (either native viewer or embedded preview).
type DisplaySink = Box<dyn AsyncWrite + Unpin + Send>;

struct InnerState {
    display: Option<DisplaySink>,
    pending_rpc: Option<PendingRpc>,
    serial: u64,
    closed_flag: bool,
}

/// Generic tagged-frame multiplexer (`P`/`D`/`R`/`E`/`O`/`C`) over any async
/// byte stream pair (either inner iroh `(SendStream, RecvStream)` in production
/// or `tokio::io::duplex` in unit tests).
pub struct Computer<W: AsyncWrite + Unpin + Send + 'static> {
    writer: Arc<Mutex<W>>,
    state: Arc<Mutex<InnerState>>,
    rpc_lock: Arc<Mutex<()>>,
    closed_notify: Arc<Notify>,
    sent_fin: Arc<AtomicBool>,
    view_task: Mutex<Option<JoinHandle<()>>>,
    preview_active: AtomicBool,
    pub password: Option<String>,
    title_suffix: String,
    exe_dir: PathBuf,
    boot_deadline: Option<Instant>,
}

impl<W: AsyncWrite + Unpin + Send + 'static> Computer<W> {
    pub fn new(
        writer: W,
        password: Option<String>,
        title_suffix: String,
        exe_dir: PathBuf,
        boot_deadline: Option<Instant>,
    ) -> Arc<Self> {
        Arc::new(Self {
            writer: Arc::new(Mutex::new(writer)),
            state: Arc::new(Mutex::new(InnerState {
                display: None,
                pending_rpc: None,
                serial: 0,
                closed_flag: true,
            })),
            rpc_lock: Arc::new(Mutex::new(())),
            closed_notify: Arc::new(Notify::new()),
            sent_fin: Arc::new(AtomicBool::new(false)),
            view_task: Mutex::new(None),
            preview_active: AtomicBool::new(false),
            password,
            title_suffix,
            exe_dir,
            boot_deadline,
        })
    }

    pub async fn send(&self, tag: u8, data: &[u8]) -> io::Result<()> {
        let mut w = self.writer.lock().await;
        write_frame(&mut *w, tag, data).await
    }

    pub async fn heartbeat(self: Arc<Self>) -> io::Result<()> {
        loop {
            self.send(b'P', b"").await?;
            tokio::time::sleep(Duration::from_secs(4)).await;
        }
    }

    /// Consume incoming `P`/`D`/`R`/`E`/`C` frames until clean EOF (permitted
    /// only after `sent_fin` is armed) or protocol error.
    pub async fn pump<R: AsyncRead + Unpin>(self: Arc<Self>, mut reader: R) -> io::Result<()> {
        loop {
            let mut head = [0u8; 5];
            let first = reader.read(&mut head[..1]).await?;
            if first == 0 {
                if self.sent_fin.load(Ordering::Acquire) {
                    return Ok(());
                }
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected EOF on resident stream",
                ));
            }
            reader.read_exact(&mut head[1..5]).await?;
            let tag = head[0];
            let size = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
            match tag {
                b'D' if (1..=MAX_DISPLAY_FRAME).contains(&size) => {
                    let mut data = vec![0u8; size];
                    reader.read_exact(&mut data).await?;
                    let mut st = self.state.lock().await;
                    if let Some(sink) = st.display.as_mut() {
                        let write_ok = timeout(Duration::from_secs(2), async {
                            sink.write_all(&data).await?;
                            sink.flush().await
                        })
                        .await;
                        if !matches!(write_ok, Ok(Ok(()))) {
                            if let Some(mut dead) = st.display.take() {
                                let _ = dead.shutdown().await;
                            }
                        }
                    }
                }
                b'R' if (9..=MAX_RPC_FRAME).contains(&size) => {
                    let mut data = vec![0u8; size];
                    reader.read_exact(&mut data).await?;
                    let serial = u64::from_be_bytes(data[..8].try_into().unwrap());
                    let mut st = self.state.lock().await;
                    if st.pending_rpc.as_ref().is_some_and(|p| p.serial == serial)
                        && let Some(pending) = st.pending_rpc.take()
                    {
                        let _ = pending.tx.send(data[8..].to_vec());
                    }
                }
                b'E' if size == 0 => {
                    let mut st = self.state.lock().await;
                    if let Some(mut dead) = st.display.take() {
                        let _ = dead.shutdown().await;
                    }
                }
                b'C' if size == 0 => {
                    let mut st = self.state.lock().await;
                    st.closed_flag = true;
                    drop(st);
                    self.closed_notify.notify_waiters();
                }
                b'P' if size == 0 => {}
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid display frame",
                    ));
                }
            }
        }
    }

    pub async fn wait_closed(&self) {
        loop {
            let notified = self.closed_notify.notified();
            {
                let st = self.state.lock().await;
                if st.closed_flag {
                    return;
                }
            }
            notified.await;
        }
    }

    pub async fn rpc(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        let _guard = self.rpc_lock.lock().await;
        let (tx, rx) = oneshot::channel();
        let serial = {
            let mut st = self.state.lock().await;
            st.serial += 1;
            let s = st.serial;
            st.pending_rpc = Some(PendingRpc { serial: s, tx });
            s
        };
        let mut payload = Vec::with_capacity(8 + data.len());
        payload.extend_from_slice(&serial.to_be_bytes());
        payload.extend_from_slice(data);
        if self.send(b'R', &payload).await.is_err() {
            let mut st = self.state.lock().await;
            st.pending_rpc = None;
            return Err("rpc send failed".into());
        }
        let boot_rem = self
            .boot_deadline
            .map(|d| d.saturating_duration_since(Instant::now()));
        let wait = rpc_timeout(serial, data, boot_rem);
        let result = timeout(wait, rx).await;
        let mut st = self.state.lock().await;
        st.pending_rpc = None;
        drop(st);
        match result {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(_)) => Err("rpc channel dropped".into()),
            Err(_) => Err("rpc timed out".into()),
        }
    }

    /// Serve one authenticated read-only `"preview"` RFB connection for Koru's
    /// embedded desktop preview pane (`computer.py:Computer.watch`).
    pub async fn watch<R, S>(self: Arc<Self>, mut reader: R, mut writer: S)
    where
        R: AsyncRead + Unpin + Send,
        S: AsyncWrite + Unpin + Send + 'static,
    {
        let Some(ref password) = self.password else {
            return;
        };
        {
            let vt = self.view_task.lock().await;
            if vt.as_ref().is_some_and(|h| !h.is_finished()) {
                return;
            }
            let st = self.state.lock().await;
            if !st.closed_flag {
                return;
            }
        }
        let mut greeting = Vec::with_capacity(1 + password.len());
        greeting.push(1);
        greeting.extend_from_slice(password.as_bytes());
        if writer.write_all(&greeting).await.is_err() || writer.flush().await.is_err() {
            return;
        }
        {
            let mut st = self.state.lock().await;
            if !st.closed_flag {
                return;
            }
            st.display = Some(Box::new(writer));
            st.closed_flag = false;
        }
        self.preview_active.store(true, Ordering::Release);

        let handshake_result = timeout(Duration::from_secs(25), async {
            self.send(b'O', b"").await?;
            const PIXEL_FMT: [u8; 20] = [
                0x00, 0x00, 0x00, 0x00, 0x20, 0x18, 0x00, 0x01, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff,
                0x00, 0x08, 0x10, 0x00, 0x00, 0x00,
            ];
            const ENCODINGS: [u8; 16] = [
                0x02, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff,
                0xff, 0x21,
            ];
            let steps: [Option<&[u8]>; 6] = [
                Some(b"RFB 003.008\n"),
                Some(b"\x02"),
                None, // 16-byte DES challenge response
                Some(b"\x01"),
                Some(&PIXEL_FMT),
                Some(&ENCODINGS),
            ];
            for expected in steps {
                let len = expected.map_or(16, |e| e.len());
                let mut buf = vec![0u8; len];
                reader.read_exact(&mut buf).await?;
                if let Some(exp) = expected
                    && buf.as_slice() != exp
                {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "bad rfb step"));
                }
                self.send(b'D', &buf).await?;
            }
            Ok::<(), io::Error>(())
        })
        .await;

        if matches!(handshake_result, Ok(Ok(()))) {
            let mut req = [0u8; 10];
            while reader.read_exact(&mut req).await.is_ok() {
                if req[0] != 3 || req[1] > 1 {
                    break;
                }
                if self.send(b'D', &req).await.is_err() {
                    break;
                }
            }
        }

        {
            let mut st = self.state.lock().await;
            if let Some(mut dead) = st.display.take() {
                let _ = dead.shutdown().await;
            }
        }
        let _ = self.send(b'C', b"").await;
        let _ = timeout(Duration::from_secs(4), self.wait_closed()).await;
        self.preview_active.store(false, Ordering::Release);
    }

    /// Spawn native `koru.exe --local-bot-desktop`, hand credentials over stdin
    /// (`rfb1 <port> <nonce_hex> <password>[ <name_hex>[ <avatar>]]`), verify
    /// the 32-byte nonce on the loopback connection, and wait for `READY\n` on
    /// stdout before returning `true`.
    pub async fn attach(self: Arc<Self>) -> bool {
        let Some(password) = self.password.clone() else {
            return false;
        };
        // If a read-only preview pane is currently attached, close its sink so
        // it sends `C` and releases the display slot before opening the viewer.
        if self.preview_active.load(Ordering::Acquire) {
            {
                let mut st = self.state.lock().await;
                if let Some(mut dead) = st.display.take() {
                    let _ = dead.shutdown().await;
                }
            }
            let _ = timeout(Duration::from_secs(4), self.wait_closed()).await;
        }
        let mut view_slot = self.view_task.lock().await;
        if view_slot.as_ref().is_some_and(|h| !h.is_finished()) {
            return false;
        }
        {
            let st = self.state.lock().await;
            if !st.closed_flag {
                return false;
            }
        }

        let (ready_tx, ready_rx) = oneshot::channel::<bool>();
        let me = Arc::clone(&self);
        let handle = tokio::spawn(async move {
            me.run_viewer(password, ready_tx).await;
        });
        *view_slot = Some(handle);
        drop(view_slot);

        let attached = matches!(
            timeout(Duration::from_secs(25), ready_rx).await,
            Ok(Ok(true))
        );
        if !attached {
            self.cancel_viewer().await;
        }
        attached
    }

    async fn run_viewer(self: Arc<Self>, password: String, ready_tx: oneshot::Sender<bool>) {
        let nonce = random_bytes::<32>();
        let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await else {
            let _ = ready_tx.send(false);
            return;
        };
        let Ok(addr) = listener.local_addr() else {
            let _ = ready_tx.send(false);
            return;
        };
        let exe_name = if cfg!(windows) { "koru.exe" } else { "koru" };
        let viewer_bin = self.exe_dir.join(exe_name);
        let Ok(mut child) = Command::new(&viewer_bin)
            .arg("--local-bot-desktop")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            let _ = ready_tx.send(false);
            return;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let line = format!(
                "rfb1 {} {} {}{}",
                addr.port(),
                hex_encode(&nonce),
                password,
                self.title_suffix
            );
            let _ = stdin.write_all(line.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill().await;
            let _ = child.wait().await;
            let _ = ready_tx.send(false);
            return;
        };

        let me = Arc::clone(&self);
        let ready_sent = Arc::new(AtomicBool::new(false));
        let ready_sent_clone = Arc::clone(&ready_sent);
        let mut session = tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                let _ = ready_tx.send(false);
                return;
            };
            drop(listener);
            let (mut upstream, pipe) = stream.into_split();
            let mut proof = [0u8; 32];
            if upstream.read_exact(&mut proof).await.is_err() || !constant_time_eq(&proof, &nonce) {
                let _ = ready_tx.send(false);
                return;
            }
            {
                let mut st = me.state.lock().await;
                st.display = Some(Box::new(pipe));
                st.closed_flag = false;
            }
            if me.send(b'O', b"").await.is_ok() {
                let me_tx = Arc::clone(&me);
                let mut transmit = tokio::spawn(async move {
                    let mut buf = vec![0u8; MAX_DISPLAY_FRAME];
                    loop {
                        match upstream.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if me_tx.send(b'D', &buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
                let mut ack_reader = BufReader::new(stdout);
                let mut line = Vec::new();
                let ready = tokio::select! {
                    _ = &mut transmit => false,
                    res = ack_reader.read_until(b'\n', &mut line) => {
                        res.is_ok() && line == b"READY\n"
                    }
                };
                if ready {
                    ready_sent_clone.store(true, Ordering::Release);
                    let _ = ready_tx.send(true);
                    let _ = transmit.await;
                } else {
                    transmit.abort();
                    let _ = ready_tx.send(false);
                }
            } else {
                let _ = ready_tx.send(false);
            }
            {
                let mut st = me.state.lock().await;
                if let Some(mut dead) = st.display.take() {
                    let _ = dead.shutdown().await;
                }
            }
            let _ = me.send(b'C', b"").await;
            let _ = timeout(Duration::from_secs(4), me.wait_closed()).await;
        });

        let exited_first = tokio::select! {
            _ = &mut session => false,
            _ = child.wait() => true,
        };
        if exited_first {
            let _ = timeout(Duration::from_millis(4500), &mut session).await;
        }
        session.abort();
        if ready_sent.load(Ordering::Acquire) {
            let _ = timeout(Duration::from_millis(500), child.wait()).await;
        }
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill().await;
        }
        let _ = child.wait().await;
    }

    pub async fn cancel_viewer(&self) {
        let handle = self.view_task.lock().await.take();
        if let Some(h) = handle {
            h.abort();
            let _ = h.await;
        }
        let need_close = {
            let mut st = self.state.lock().await;
            if let Some(mut dead) = st.display.take() {
                let _ = dead.shutdown().await;
            }
            !st.closed_flag
        };
        if need_close {
            let _ = self.send(b'C', b"").await;
            let _ = timeout(Duration::from_secs(4), self.wait_closed()).await;
        }
    }

    /// Perform clean half-close of the display/RPC stream and wait for the
    /// remote EOF receipt (`computer.py:Computer.finish_remote`).
    pub async fn finish_stream(
        &self,
        pump: JoinHandle<io::Result<()>>,
        heartbeat: JoinHandle<io::Result<()>>,
    ) -> io::Result<()> {
        timeout(Duration::from_secs(8), async {
            heartbeat.abort();
            let _ = heartbeat.await;
            self.cancel_viewer().await;
            self.wait_closed().await;
            if pump.is_finished() {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "Resident stream lost before shutdown.",
                ));
            }
            self.sent_fin.store(true, Ordering::Release);
            {
                let mut w = self.writer.lock().await;
                w.flush().await?;
                w.shutdown().await?;
            }
            pump.await
                .map_err(|_| io::Error::other("pump task panicked"))?
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "shutdown timed out"))?
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Inner iroh UDP datagram <-> 2-byte length-prefixed stream bridge
/// (ported from `cloud_peer.rs:carrier`).
struct InnerUdpBridge {
    addr: SocketAddr,
    pump: JoinHandle<()>,
}

impl Drop for InnerUdpBridge {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

pub(crate) async fn bind_inner_endpoint() -> io::Result<Endpoint> {
    Endpoint::builder(presets::Minimal)
        .clear_ip_transports()
        .bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .map_err(|_| io::Error::other("inner endpoint bind_addr failed"))?
        .relay_mode(RelayMode::Disabled)
        .portmapper_config(PortmapperConfig::Disabled)
        .alpns(vec![INNER_ALPN.to_vec()])
        .bind()
        .await
        .map_err(|_| io::Error::other("inner endpoint bind failed"))
}

async fn start_udp_bridge<R, W>(
    ep: &Endpoint,
    mut reader: R,
    mut writer: W,
) -> io::Result<InnerUdpBridge>
where
    R: AsyncRead + Send + Unpin + 'static,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let addr = socket.local_addr()?;
    let paths = ep.bound_sockets();
    if paths.len() != 1 || !paths[0].ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "inner endpoint must bind loopback",
        ));
    }
    socket.connect(paths[0]).await?;
    let pump = tokio::spawn(async move {
        let outbound = async {
            let mut buf = vec![0u8; 65_535];
            loop {
                let n = socket.recv(&mut buf).await?;
                writer.write_u16(n as u16).await?;
                writer.write_all(&buf[..n]).await?;
                writer.flush().await?;
            }
            #[allow(unreachable_code)]
            Ok::<(), io::Error>(())
        };
        let inbound = async {
            let mut buf = vec![0u8; 65_535];
            loop {
                let n = reader.read_u16().await? as usize;
                if n == 0 {
                    return Err(io::Error::from(io::ErrorKind::InvalidData));
                }
                reader.read_exact(&mut buf[..n]).await?;
                if socket.send(&buf[..n]).await? != n {
                    return Err(io::Error::from(io::ErrorKind::WriteZero));
                }
            }
            #[allow(unreachable_code)]
            Ok::<(), io::Error>(())
        };
        tokio::select! {
            _ = outbound => (),
            _ = inbound => (),
        }
    });
    Ok(InnerUdpBridge { addr, pump })
}

/// Shutdown handle for a connected Pool session, separating the live
/// display/chat streams from the outer+inner iroh teardown state.
pub struct PoolShutdown {
    echo: RecvStream,
    inner_conn: Connection,
    inner_ep: Endpoint,
    udp_bridge: Option<InnerUdpBridge>,
    outer_task: JoinHandle<io::Result<()>>,
}

/// Complete connected Pool session carrying the display/RPC `Computer`,
/// the display receiver, the chat JSONL streams, and the shutdown handle.
pub struct PoolCarrier {
    pub computer: Arc<Computer<SendStream>>,
    pub disp_rx: RecvStream,
    pub chat_tx: SendStream,
    pub chat_rx: RecvStream,
    pub shutdown: PoolShutdown,
}

impl PoolCarrier {
    /// Dial the Koru Cloud Pod over `koru/compute/seat/2`, tunnel the inner
    /// `koru/local-computer-preview/1` QUIC session in-process, verify the
    /// 8-byte VNC/LightVM1 greeting, and return the live carrier.
    pub async fn connect(
        selector: String,
        light: bool,
        rejoining: bool,
        title_suffix: String,
        exe_dir: PathBuf,
        boot_deadline: Instant,
    ) -> io::Result<Self> {
        let remaining = || -> io::Result<Duration> {
            let rem = boot_deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Guest startup timed out.",
                ))
            } else {
                Ok(rem)
            }
        };

        let desktop = !light;
        let intent = if rejoining {
            BotSessionIntent::Rejoin
        } else {
            BotSessionIntent::Offer
        };

        let dialer = timeout(
            remaining()?,
            Dialer::new(koru_network_iroh::PRODUCTION_RELAY_URL),
        )
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
        let client_key = dialer.public_key();
        let selector_auth = selector.clone();
        let auth_wait = remaining()?.min(Duration::from_secs(30));
        let AccountOperationResult::BotSession { request, peer } = timeout(
            auth_wait,
            tokio::task::spawn_blocking(move || {
                authorize(Operation::Connect {
                    intent,
                    desktop,
                    selector: selector_auth,
                    client: client_key,
                    pod_id: None,
                })
            }),
        )
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
        .map_err(|_| io::Error::other("authorize task failed"))??
        else {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        };

        let outer = timeout(
            remaining()?,
            dialer.connect(&peer, &request, desktop, &selector),
        )
        .await
        .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;

        let (mut to_outer_w, to_outer_r) = tokio::io::duplex(262_144);
        let (from_outer_w, mut from_outer_r) = tokio::io::duplex(262_144);
        let outer_task = tokio::spawn(outer.forward(to_outer_r, from_outer_w));

        let inner_ep = bind_inner_endpoint().await?;
        let handshake = async {
            to_outer_w.write_all(inner_ep.id().as_bytes()).await?;
            to_outer_w.flush().await?;
            let mut key = [0u8; 32];
            from_outer_r.read_exact(&mut key).await?;
            let guest_id = EndpointId::from_bytes(&key)
                .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
            if guest_id == inner_ep.id() {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            let udp_bridge = start_udp_bridge(&inner_ep, from_outer_r, to_outer_w).await?;
            let target = EndpointAddr::new(guest_id).with_ip_addr(udp_bridge.addr);
            let inner_conn = timeout(
                Duration::from_secs(15),
                inner_ep.connect(target, INNER_ALPN),
            )
            .await
            .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
            .map_err(|_| io::Error::from(io::ErrorKind::NotConnected))?;
            if inner_conn.remote_id() != guest_id || inner_conn.alpn() != INNER_ALPN {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }

            let (mut control, mut echo) = inner_conn
                .open_bi()
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::NotConnected))?;
            let mut hello = [MODE_RESIDENT; 17];
            hello[1..].copy_from_slice(Uuid::new_v4().as_bytes());
            control
                .write_all(&hello)
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
            let mut response = [0u8; 17];
            echo.read_exact(&mut response)
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            if response != hello {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }

            let (mut disp_tx, mut disp_rx) = inner_conn
                .open_bi()
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::NotConnected))?;
            disp_tx
                .write_all(&[MODE_RESIDENT])
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;

            let (mut chat_tx, chat_rx) = inner_conn
                .open_bi()
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::NotConnected))?;
            chat_tx
                .write_all(b"C")
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;

            let ping = *Uuid::new_v4().as_bytes();
            control
                .write_all(&ping)
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
            control
                .finish()
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
            echo.read_exact(&mut response[..16])
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            if response[..16] != ping {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }

            let mut pwd_bytes = [0u8; 8];
            disp_rx
                .read_exact(&mut pwd_bytes)
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            if !pwd_bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            if (&pwd_bytes == b"LightVM1") != light {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Guest mode mismatch",
                ));
            }
            let password = if light {
                None
            } else {
                Some(std::str::from_utf8(&pwd_bytes).unwrap().to_owned())
            };
            let computer = Computer::new(
                disp_tx,
                password,
                title_suffix,
                exe_dir,
                Some(boot_deadline),
            );
            Ok((
                computer, disp_rx, chat_tx, chat_rx, echo, inner_conn, udp_bridge,
            ))
        };

        match timeout(remaining()?, handshake).await {
            Ok(Ok((computer, disp_rx, chat_tx, chat_rx, echo, inner_conn, udp_bridge))) => {
                Ok(Self {
                    computer,
                    disp_rx,
                    chat_tx,
                    chat_rx,
                    shutdown: PoolShutdown {
                        echo,
                        inner_conn,
                        inner_ep,
                        udp_bridge: Some(udp_bridge),
                        outer_task,
                    },
                })
            }
            other => {
                inner_ep.close().await;
                outer_task.abort();
                match other {
                    Ok(Err(e)) => Err(e),
                    Err(_) => Err(io::Error::from(io::ErrorKind::TimedOut)),
                    Ok(Ok(_)) => unreachable!(),
                }
            }
        }
    }
}

impl PoolShutdown {
    /// Perform clean Pool shutdown: half-close inner streams, verify guest
    /// `echo` EOF, close inner QUIC while keeping the outer duplex pipe open
    /// until the host drains `peer.py`, and finally verify the Pod's
    /// authenticated `b"closed"` uni-stream receipt via `outer_task`.
    pub async fn finish_remote(
        mut self,
        computer: &Computer<SendStream>,
        mut chat_tx: SendStream,
        pump: JoinHandle<io::Result<()>>,
        heartbeat: JoinHandle<io::Result<()>>,
    ) -> bool {
        let _ = chat_tx.finish();
        let inner_ok = async {
            computer.finish_stream(pump, heartbeat).await?;
            let tail = timeout(Duration::from_secs(6), self.echo.read_to_end(1))
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
                .map_err(|_| io::Error::from(io::ErrorKind::ConnectionReset))?;
            if !tail.is_empty() {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            self.inner_conn.close(0u32.into(), b"done");
            self.inner_ep.close().await;
            Ok::<(), io::Error>(())
        }
        .await
        .is_ok();

        if !inner_ok {
            self.inner_conn.close(1u32.into(), b"abort");
            self.inner_ep.close().await;
            self.udp_bridge.take();
            self.outer_task.abort();
            return false;
        }

        // Keep `to_outer_w` alive inside `udp_bridge.pump` while the Pod's
        // `peer.py` finishes draining the guest vsock and closes `from_outer_r`.
        if let Some(mut bridge) = self.udp_bridge.take() {
            let _ = timeout(Duration::from_secs(6), &mut bridge.pump).await;
            drop(bridge);
        }

        // Now `outer_task` (`Carrier::forward`) finishes `select!` and awaits
        // the Pod's authenticated `b"closed"` uni-stream receipt (up to 16s).
        matches!(
            timeout(Duration::from_secs(20), self.outer_task).await,
            Ok(Ok(Ok(())))
        )
    }

    pub async fn abort(mut self, computer: &Computer<SendStream>) {
        computer.cancel_viewer().await;
        self.inner_conn.close(1u32.into(), b"detach");
        self.inner_ep.close().await;
        self.udp_bridge.take();
        self.outer_task.abort();
    }
}
