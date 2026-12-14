// SPDX-License-Identifier: MPL-2.0
//! A dedicated reader decodes RFB. A single writer orders all input and
//! update requests. Neither network I/O nor a slow desktop blocks winit.
use super::rfb;
use koru_draw::{geometry::Rect, scene, theme};
use std::{
    io::{self, Write},
    net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpStream},
    sync::{
        Arc, Mutex,
        mpsc::{self, SyncSender},
    },
    time::Duration,
};
use vello::{
    Scene,
    kurbo::Affine,
    peniko::{Blob, ImageAlphaType, ImageBrush, ImageData, ImageFormat},
};
use winit::{event::WindowEvent, event_loop::EventLoopProxy};
mod input;

pub(super) struct Ticket {
    port: u16,
    nonce: [u8; 32],
    password: [u8; 8],
    name: String,
    pub(super) avatar: Option<u8>,
}

impl Ticket {
    pub(super) fn title(&self) -> String {
        format!("{}’s computer", self.name)
    }
}

pub(super) fn ticket(line: &str) -> Option<Ticket> {
    let mut fields = line.strip_prefix("rfb1 ")?.split(' ');
    let port = fields.next()?.parse::<u16>().ok()?;
    let token = fields.next()?;
    let password = fields.next()?.as_bytes();
    let name = if let Some(encoded) = fields.next() {
        if encoded.is_empty()
            || encoded.len() > 768
            || encoded.len() % 2 != 0
            || !encoded.is_ascii()
        {
            return None;
        }
        let bytes = (0..encoded.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let name = String::from_utf8(bytes).ok()?;
        if name.chars().any(char::is_control) || name.trim().is_empty() {
            return None;
        }
        name
    } else {
        "Bot".into()
    };
    // Earlier operators only send a name or omit both display fields.
    let avatar = if let Some(index) = fields.next() {
        if index.len() > 3 || !index.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(index.parse().ok()?)
    } else {
        None
    };
    if fields.next().is_some()
        || port < 1024
        || token.len() != 64
        || !token
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        || !password
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return None;
    }
    let mut nonce = [0; 32];
    for (i, v) in nonce.iter_mut().enumerate() {
        *v = u8::from_str_radix(&token[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(Ticket {
        port,
        name,
        avatar,
        nonce,
        password: password.try_into().ok()?,
    })
}

#[derive(Clone, Copy)]
pub(super) enum Wake {
    Web,
    Frame,
    Closed,
}
type Latest = Arc<Mutex<Option<(ImageBrush, Option<rfb::Screen>)>>>;

fn receive(
    ticket: Ticket,
    proxy: &EventLoopProxy<Wake>,
    latest: Latest,
    tx: SyncSender<Vec<u8>>,
    rx: mpsc::Receiver<Vec<u8>>,
) -> io::Result<()> {
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, ticket.port);
    let mut socket = TcpStream::connect_timeout(&address.into(), Duration::from_secs(3))?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(Duration::from_secs(12)))?;
    socket.set_write_timeout(Some(Duration::from_secs(4)))?;
    socket.write_all(&ticket.nonce)?;
    let mut frame = rfb::connect(&mut socket, &ticket.password)?;
    let mut writer = socket.try_clone()?;
    std::thread::Builder::new()
        .name("desktop-input".into())
        .spawn(move || {
            for data in rx {
                if writer.write_all(&data).is_err() {
                    break;
                }
            }
            let _ = writer.shutdown(Shutdown::Both);
        })?;
    let mut reader = io::BufReader::new(socket);
    let mut first = true;
    loop {
        if !frame.update(&mut reader)? {
            continue;
        }
        if frame.painted {
            if first {
                // An unchanged screen can legitimately stay silent indefinitely.
                reader.get_ref().set_read_timeout(None)?;
                first = false;
            }
            let image = ImageBrush::new(ImageData {
                data: Blob::new(Arc::new(frame.rgba.clone())),
                format: ImageFormat::Rgba8,
                alpha_type: ImageAlphaType::Alpha,
                width: frame.width.into(),
                height: frame.height.into(),
            });
            let notify = latest
                .lock()
                .unwrap()
                .replace((image, frame.screen))
                .is_none();
            if notify && proxy.send_event(Wake::Frame).is_err() {
                return Ok(());
            }
        }
        let mut request = Vec::new();
        frame.request(&mut request)?;
        if tx.send(request).is_err() {
            return Ok(());
        }
    }
}

pub(super) struct Desktop {
    latest: Latest,
    image: Option<ImageBrush>,
    tx: SyncSender<Vec<u8>>,
    input: input::Input,
    screen: Option<rfb::Screen>,
    original: Option<(u32, u32)>,
    target: Option<(u32, u32)>,
    requested: Option<(u32, u32)>,
}

impl Desktop {
    pub(super) fn start(ticket: Ticket, proxy: EventLoopProxy<Wake>) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(256);
        let view = Self {
            latest: Latest::default(),
            image: None,
            tx: tx.clone(),
            input: Default::default(),
            screen: None,
            original: None,
            target: None,
            requested: None,
        };
        let latest = view.latest.clone();
        std::thread::Builder::new()
            .name("desktop-rfb".into())
            .spawn(move || {
                let _ = receive(ticket, &proxy, latest, tx, rx);
                let _ = proxy.send_event(Wake::Closed);
            })?;
        Ok(view)
    }
    pub(super) fn refresh(&mut self) {
        let latest = self.latest.lock().unwrap().take();
        if let Some((image, screen)) = latest {
            self.original
                .get_or_insert((image.image.width, image.image.height));
            self.screen = screen;
            self.image = Some(image);
            self.request_size();
        }
    }
    pub(super) fn resize(&mut self, size: winit::dpi::PhysicalSize<u32>, fullscreen: bool) -> bool {
        if size.width == 0 || size.height == 0 {
            return true;
        }
        self.target = fullscreen.then_some((size.width, size.height));
        self.request_size()
    }

    fn request_size(&mut self) -> bool {
        let (Some(screen), Some(size)) = (self.screen, self.target.or(self.original)) else {
            return true;
        };
        if self.requested == Some(size) {
            return true;
        }
        let mut data = Vec::new();
        if screen.resize(&mut data, size.0, size.1).unwrap_or(false) {
            if self.tx.try_send(data).is_err() {
                return false;
            }
            self.requested = Some(size);
        } else {
            // A previous request can still be in flight. Recheck after its reply.
            self.requested = None;
        }
        true
    }
    pub(super) fn set_control(&mut self, enabled: bool) -> bool {
        let mut data = Vec::new();
        self.input.release(&mut data);
        rfb::encodings(&mut data, enabled).is_ok() && self.tx.try_send(data).is_ok()
    }
    pub(super) fn release(&mut self) -> bool {
        let mut data = Vec::new();
        self.input.release(&mut data);
        data.is_empty() || self.tx.try_send(data).is_ok()
    }
    pub(super) fn event(&mut self, event: &WindowEvent, scale: f64) -> bool {
        let mut data = Vec::new();
        self.input.event(event, scale, &mut data);
        data.is_empty() || self.tx.try_send(data).is_ok()
    }
    pub(super) fn draw(&mut self, canvas: &mut Scene, w: f32, h: f32, max: bool, fullscreen: bool) {
        let Some(image) = &self.image else {
            return;
        };
        let width = image.image.width as f32;
        let height = image.image.height as f32;
        let rect = fit(w, h, width, height, max, fullscreen);
        let top = if fullscreen { 0. } else { theme::CAPTION_H };
        self.input.viewport = Some((rect, width, height));
        if rect.w <= 0. || rect.h <= 0. {
            return;
        }
        scene::fill(
            canvas,
            Affine::IDENTITY,
            theme::p().canvas,
            &scene::rect(0., top, w, h - top),
        );
        scene::draw_image(
            canvas,
            Affine::translate((rect.x as f64, rect.y as f64))
                * Affine::scale((rect.w / width) as f64),
            image,
        );
    }
}

fn fit(w: f32, h: f32, width: f32, height: f32, max: bool, fullscreen: bool) -> Rect {
    let top = if fullscreen { 0. } else { theme::CAPTION_H };
    let edge = if max || fullscreen {
        0.
    } else {
        koru_window::resize::BORDER
    };
    let body = h - top - edge;
    let k = ((w - 2. * edge) / width).min(body / height).max(0.);
    Rect::new(
        (w - width * k) / 2.,
        top + (body - height * k) / 2.,
        width * k,
        height * k,
    )
}

#[cfg(test)]
mod tests;
