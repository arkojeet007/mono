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
mod clipboard;
mod input;
use clipboard::Transfer;
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

fn sequence() -> u32 {
    // SAFETY: the Win32 query takes no pointers and does not open the clipboard.
    unsafe { GetClipboardSequenceNumber() }
}

pub(super) use super::ticket::{Ticket, ticket};

#[derive(Clone, Copy)]
pub(super) enum Wake {
    Web,
    Frame,
    Closed,
}
struct Update {
    image: ImageBrush,
    screen: Option<rfb::Screen>,
    pixel_bytes: usize,
    compressed: bool,
}
type Latest = Arc<Mutex<Option<Update>>>;

fn receive(
    ticket: Ticket,
    proxy: &EventLoopProxy<Wake>,
    latest: Latest,
    tx: SyncSender<Vec<u8>>,
    rx: mpsc::Receiver<Vec<u8>>,
    transfer: Arc<Mutex<Transfer>>,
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
        if !frame.receive(&mut reader, |body| {
            let mut reply = Vec::new();
            let text = transfer.lock().unwrap().receive(body, &mut reply);
            if !reply.is_empty() {
                tx.send(reply).map_err(|_| io::ErrorKind::BrokenPipe)?;
            }
            if let Some((saved, text)) = text
                && saved == sequence()
            {
                let _ = koru_clipboard::system().set_text(&text);
            }
            Ok(())
        })? {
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
                .replace(Update {
                    image,
                    screen: frame.screen,
                    pixel_bytes: frame.pixel_bytes,
                    compressed: frame.compressed,
                })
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
    pub(super) last_update: String,
    latest: Latest,
    image: Option<ImageBrush>,
    tx: SyncSender<Vec<u8>>,
    input: input::Input,
    transfer: Arc<Mutex<Transfer>>,
    screen: Option<rfb::Screen>,
    original: Option<(u32, u32)>,
    target: Option<(u32, u32)>,
    requested: Option<(u32, u32)>,
}

impl Desktop {
    pub(super) fn start(ticket: Ticket, proxy: EventLoopProxy<Wake>) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(256);
        let view = Self {
            last_update: String::new(),
            latest: Latest::default(),
            image: None,
            tx: tx.clone(),
            input: Default::default(),
            transfer: Default::default(),
            screen: None,
            original: None,
            target: None,
            requested: None,
        };
        let latest = view.latest.clone();
        let transfer = view.transfer.clone();
        std::thread::Builder::new()
            .name("desktop-rfb".into())
            .spawn(move || {
                let _ = receive(ticket, &proxy, latest, tx, rx, transfer);
                let _ = proxy.send_event(Wake::Closed);
            })?;
        Ok(view)
    }
    pub(super) fn refresh(&mut self) {
        let latest = self.latest.lock().unwrap().take();
        if let Some(Update {
            image,
            screen,
            pixel_bytes,
            compressed,
        }) = latest
        {
            let format = if compressed { "ZRLE" } else { "Raw" };
            self.last_update = format!(
                "Last update  {format}  {:.1} KiB",
                pixel_bytes as f64 / 1024.
            );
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
    pub(super) fn set_encoding(&self, control: bool, encoding: rfb::Encoding) -> bool {
        let mut data = Vec::new();
        rfb::encodings(&mut data, control, encoding).is_ok() && self.tx.try_send(data).is_ok()
    }
    pub(super) fn set_control(&mut self, enabled: bool, encoding: rfb::Encoding) -> bool {
        self.transfer.lock().unwrap().cancel();
        let mut data = Vec::new();
        self.input.release(&mut data);
        rfb::encodings(&mut data, enabled, encoding).is_ok() && self.tx.try_send(data).is_ok()
    }
    pub(super) fn release(&mut self) -> bool {
        self.transfer.lock().unwrap().cancel();
        let mut data = Vec::new();
        self.input.release(&mut data);
        data.is_empty() || self.tx.try_send(data).is_ok()
    }
    pub(super) fn event(&mut self, event: &WindowEvent, scale: f64) -> bool {
        let mut data = Vec::new();
        match self.input.clipboard_key(event) {
            Some('c') => self.transfer.lock().unwrap().copy(sequence()),
            Some('v') => {
                let supported = {
                    let mut transfer = self.transfer.lock().unwrap();
                    transfer.cancel();
                    transfer.supported()
                };
                if supported {
                    let koru_clipboard::TextPayload::Text(text) = koru_clipboard::system().text()
                    else {
                        return true;
                    };
                    if !Transfer::paste(&text, &mut data) {
                        return true;
                    }
                }
            }
            _ if matches!(event, WindowEvent::Focused(false)) => {
                self.transfer.lock().unwrap().cancel()
            }
            _ => {}
        }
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
