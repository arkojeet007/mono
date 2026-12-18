// SPDX-License-Identifier: MPL-2.0
//! A visible context card owns one disposable, input-free RFB reader.
//! Only the latest thumbnail reaches the UI. No frame is saved to disk.
#[cfg(test)]
mod tests;
use super::{rfb, routes::Routes};
use hmac::{Hmac, Mac};
use koru_agent_accounts::cloud_routes::Route;
use koru_draw::{
    el::{ElState, FrameCx, Leaf},
    geometry::Rect,
    scene,
    text::TextEngine,
};
use koru_workspace_host::app::Wake;
use sha2::Sha256;
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpStream},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use uuid::Uuid;
use vello::{
    Scene,
    kurbo::Affine,
    peniko::{Blob, ImageAlphaType, ImageBrush, ImageData, ImageFormat},
};
use winit::event_loop::EventLoopProxy;

type Target = (Route, blake3::Hash);
type Picture = Arc<Mutex<Option<ImageBrush>>>;
// A pending clear is distinct from a mailbox with no change. Each reader
// owns a different mailbox, so an old disconnect cannot erase a new frame.
type Mailbox = Arc<Mutex<Option<Option<ImageBrush>>>>;

#[derive(Default)]
pub(crate) struct Preview {
    target: Option<Target>,
    picture: Picture,
    reader: Option<Reader>,
}
struct Reader {
    mailbox: Mailbox,
    socket: Arc<Mutex<Option<TcpStream>>>,
    cancel: mpsc::Sender<()>,
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.cancel.send(());
        if let Some(socket) = self.socket.lock().unwrap().take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}
impl Preview {
    pub(crate) fn refresh(&mut self) -> bool {
        let Some(reader) = &self.reader else {
            return false;
        };
        let Some(update) = reader.mailbox.lock().unwrap().take() else {
            return false;
        };
        let mut picture = self.picture.lock().unwrap();
        let changed = update.is_some() || picture.is_some();
        *picture = update;
        changed
    }

    pub(crate) fn revision(&self) -> Option<blake3::Hash> {
        self.target.map(|(_, stamp)| stamp)
    }
    pub(crate) fn select(&mut self, target: Option<Target>) -> bool {
        if self.target == target {
            return false;
        }
        *self = Self {
            target,
            ..Self::default()
        };
        true
    }
    pub(crate) fn leaf(&self, width: f32) -> Thumbnail {
        Thumbnail(self.picture.clone(), width)
    }
    pub(crate) fn show(&mut self, visible: bool, wake: Option<EventLoopProxy<Wake>>) {
        if !visible {
            self.reader = None;
            self.picture.lock().unwrap().take();
            return;
        }
        let (Some(target), Some(wake), None) = (self.target, wake, &self.reader) else {
            return;
        };
        let socket = Arc::new(Mutex::new(None));
        let active = socket.clone();
        let (cancel, stop) = mpsc::channel();
        let mailbox = Mailbox::default();
        let pending = mailbox.clone();
        if std::thread::Builder::new()
            .name("desktop-preview".into())
            .spawn(move || {
                let Ok(key) = read_key(target) else { return };
                loop {
                    if stop.try_recv() != Err(mpsc::TryRecvError::Empty) {
                        return;
                    }
                    let _ = watch(target.0, &key, &active, &stop, &pending, &wake);
                    active.lock().unwrap().take();
                    *pending.lock().unwrap() = Some(None);
                    if wake.send_event(Wake::Store).is_err() {
                        break;
                    }
                    // A standalone viewer owns the guest until it closes.
                    if stop.recv_timeout(Duration::from_secs(4))
                        != Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        return;
                    }
                }
            })
            .is_ok()
        {
            self.reader = Some(Reader {
                socket,
                cancel,
                mailbox,
            });
        }
    }
}

fn read_key(target: Target) -> io::Result<String> {
    let (route, stamp) = target;
    let denied = io::ErrorKind::PermissionDenied;
    if Routes::read()?.preview(route.bot) != Some(target) {
        return Err(denied.into());
    }
    let file = std::env::current_exe()?.with_file_name(format!("vm-{}.json", route.bot.simple()));
    let mut bytes = Vec::new();
    std::fs::File::open(file)?
        .take(2049)
        .read_to_end(&mut bytes)?;
    if blake3::hash(&bytes) != stamp {
        return Err(denied.into());
    }
    #[derive(serde::Deserialize)]
    struct Ticket {
        key: String,
    }
    Ok(serde_json::from_slice::<Ticket>(&bytes)?.key)
}

fn authenticate(
    socket: &mut (impl Read + Write),
    route: Route,
    key: &str,
    challenge: Uuid,
) -> io::Result<[u8; 8]> {
    socket.write_all(challenge.as_bytes())?;
    let mut nonce = [0; 32];
    let mut mac = [0; 32];
    socket.read_exact(&mut nonce)?;
    socket.read_exact(&mut mac)?;
    let proof = |purpose: &[u8]| {
        let mut digest = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap();
        if route.remote {
            digest.update(b"koru/resident-remote/v1\0")
        }
        digest.update(purpose);
        digest.update(challenge.as_bytes());
        digest.update(&nonce);
        if route.remote {
            for id in [route.owner, route.bot, route.thread] {
                digest.update(id.as_bytes())
            }
        }
        digest
    };
    proof(b"operator")
        .verify_slice(&mac)
        .map_err(|_| io::ErrorKind::PermissionDenied)?;
    socket.write_all(&proof(b"preview").finalize().into_bytes())?;
    let mut ticket = [0; 9];
    socket.read_exact(&mut ticket)?;
    if ticket[0] != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(ticket[1..].try_into().unwrap())
}

fn watch(
    route: Route,
    key: &str,
    active: &Mutex<Option<TcpStream>>,
    stop: &mpsc::Receiver<()>,
    pending: &Mailbox,
    wake: &EventLoopProxy<Wake>,
) -> io::Result<()> {
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, route.port);
    let mut stream = TcpStream::connect_timeout(&address.into(), Duration::from_secs(2))?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    *active.lock().unwrap() = Some(stream.try_clone()?);
    if stop.try_recv() != Err(mpsc::TryRecvError::Empty) {
        return Ok(());
    }
    let password = authenticate(&mut stream, route, key, Uuid::new_v4())?;
    let mut frame = rfb::negotiate(&mut stream, &password, None, true)?;
    let mut reader = io::BufReader::new(stream);
    while stop.try_recv() == Err(mpsc::TryRecvError::Empty) {
        if !frame.receive(&mut reader, |_| Ok(()))? {
            continue;
        }
        if frame.painted {
            reader.get_ref().set_read_timeout(None)?;
            let image = thumbnail(&frame);
            if stop.try_recv() != Err(mpsc::TryRecvError::Empty) {
                break;
            }
            *pending.lock().unwrap() = Some(Some(image));
            if wake.send_event(Wake::Store).is_err() {
                break;
            }
            if stop.recv_timeout(Duration::from_millis(750)) != Err(mpsc::RecvTimeoutError::Timeout)
            {
                break;
            }
        }
        frame.request(reader.get_mut())?;
    }
    Ok(())
}

fn thumbnail(frame: &rfb::Frame) -> ImageBrush {
    let (w, h) = (usize::from(frame.width), usize::from(frame.height));
    let step = w.div_ceil(720).max(h.div_ceil(480));
    let mut pixels = Vec::with_capacity(4 * w.div_ceil(step) * h.div_ceil(step));
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let i = (y * w + x) * 4;
            pixels.extend_from_slice(&frame.rgba[i..i + 4]);
        }
    }
    ImageBrush::new(ImageData {
        data: Blob::new(Arc::new(pixels)),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: w.div_ceil(step) as u32,
        height: h.div_ceil(step) as u32,
    })
}

pub(crate) struct Thumbnail(Picture, f32);
impl Leaf for Thumbnail {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.1, self.1 * 0.625)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        let shape = scene::rrect(at.x, at.y, at.w, at.h, 10.);
        scene::fill(canvas, root, cx.palette().ground, &shape);
        let Some(image) = self.0.lock().unwrap().clone() else {
            let icon = engine.icon_layout(koru_draw::icons::DESKTOP, 24.);
            scene::draw_layout(
                canvas,
                root,
                &icon,
                at.x + (at.w - icon.width()) * 0.5,
                scene::centre_y_in(&icon, at),
                Some(cx.palette().text_dim),
            );
            return;
        };
        let (w, h) = (image.image.width as f32, image.image.height as f32);
        let scale = (at.w / w).min(at.h / h);
        let offset = (
            at.x + (at.w - w * scale) * 0.5,
            at.y + (at.h - h * scale) * 0.5,
        );
        canvas.push_clip_layer(vello::peniko::Fill::NonZero, root, &shape);
        scene::draw_image(
            canvas,
            root * Affine::translate((offset.0 as f64, offset.1 as f64))
                * Affine::scale(scale as f64),
            &image,
        );
        canvas.pop_layer();
    }
}
