// SPDX-License-Identifier: MPL-2.0
//! RFB 3.8 for TigerVNC over Koru's private transport. While controlling,
//! Windows moves the local pointer independently of guest redraws.
use std::io::{self, ErrorKind, Read, Write};
#[path = "rfb/zrle.rs"]
mod zrle;

const ZRLE: i32 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Encoding {
    Raw,
    #[default]
    Zrle,
}
use windows::{
    Win32::Security::Cryptography::{
        BCRYPT_DES_ECB_ALG_HANDLE, BCRYPT_KEY_HANDLE, BCryptEncrypt, BCryptGenerateSymmetricKey,
    },
    core::Owned,
};

const VERSION: &[u8; 12] = b"RFB 003.008\n";
const VNC_AUTH: u8 = 2;
const MAX_EDGE: u32 = 4096;
const MAX_PIXELS: u32 = 4096 * 2160;
const MAX_RECTS: u16 = 8192;
const EXTENDED_DESKTOP_SIZE: i32 = -308;
const DESKTOP_SIZE: i32 = -223;
const CURSOR: i32 = -239;

fn valid_size(width: u32, height: u32) -> bool {
    (1..=MAX_EDGE).contains(&width)
        && (1..=MAX_EDGE).contains(&height)
        && width * height <= MAX_PIXELS
}

/// SetDesktopSize is permitted only after an ExtendedDesktopSize announcement.
/// Preserve the server's screen ID and all flags. Don't replace a multi-head
/// configuration or change any local pixels until the server accepts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Screen {
    pub width: u16,
    pub height: u16,
    id: [u8; 4],
    flags: [u8; 4],
}

impl Screen {
    pub(super) fn resize(
        &self,
        stream: &mut impl Write,
        width: u32,
        height: u32,
    ) -> io::Result<bool> {
        if !valid_size(width, height) || (width, height) == (self.width.into(), self.height.into())
        {
            return Ok(false);
        }
        let [w1, w2] = (width as u16).to_be_bytes();
        let [h1, h2] = (height as u16).to_be_bytes();
        stream.write_all(&[251, 0, w1, w2, h1, h2, 1, 0])?;
        stream.write_all(&self.id)?;
        stream.write_all(&[0, 0, 0, 0, w1, w2, h1, h2])?;
        stream.write_all(&self.flags)?;
        stream.flush()?;
        Ok(true)
    }
}

struct Layout {
    width: u16,
    height: u16,
    screen: Option<Screen>,
}

fn extended_layout(
    stream: &mut impl Read,
    width: u16,
    height: u16,
    denied: bool,
) -> io::Result<Option<Layout>> {
    let [count, ..] = read::<4>(stream)?;
    let mut screen = None;
    for _ in 0..count {
        let id = read(stream)?;
        let x = u16::from_be_bytes(read(stream)?);
        let y = u16::from_be_bytes(read(stream)?);
        let w = u16::from_be_bytes(read(stream)?);
        let h = u16::from_be_bytes(read(stream)?);
        let flags = read(stream)?;
        // On failure all geometry fields are undefined. Consume them,
        // retaining the previous screen and pixel buffer unchanged.
        if denied {
            continue;
        }
        require(x < width && (1..=width - x).contains(&w))?;
        require(y < height && (1..=height - y).contains(&h))?;
        if count == 1 && (w, h) == (width, height) {
            screen = Some(Screen {
                width,
                height,
                id,
                flags,
            });
        }
    }
    Ok((!denied).then_some(Layout {
        width,
        height,
        screen,
    }))
}

pub(super) struct Frame {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
    pub screen: Option<Screen>,
    pub painted: bool,
    pub pixel_bytes: usize,
    pub compressed: bool,
    zrle: zrle::Decoder,
    resized: bool,
}

fn require(condition: bool) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(ErrorKind::InvalidData.into())
    }
}

fn read<const N: usize>(stream: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn discard(stream: &mut impl Read, limit: u32) -> io::Result<()> {
    let length = u32::from_be_bytes(read(stream)?);
    require(length <= limit)?;
    let mut limited = stream.take(u64::from(length));
    require(io::copy(&mut limited, &mut io::sink())? == u64::from(length))
}

// VncAuth uses two independent DES blocks with each password byte's bits
// reversed. It is only a compatibility handshake inside the encrypted link.
fn answer(password: &[u8; 8], challenge: &[u8; 16]) -> io::Result<[u8; 16]> {
    let mut key = BCRYPT_KEY_HANDLE::default();
    let mut result = [0; 16];
    let mut written = 0;
    // SAFETY: The algorithm pseudo-handle is permanent. CNG allocates the
    // key object and the Owned handle destroys it even on encryption error.
    // All input and output slices outlive these synchronous calls.
    unsafe {
        let status = BCryptGenerateSymmetricKey(
            BCRYPT_DES_ECB_ALG_HANDLE,
            &mut key,
            None,
            &password.map(u8::reverse_bits),
            0,
        );
        if status.is_err() {
            return Err(ErrorKind::Unsupported.into());
        }
        let key = Owned::new(key);
        let status = BCryptEncrypt(
            *key,
            Some(challenge),
            None,
            None,
            Some(&mut result),
            &mut written,
            Default::default(),
        );
        require(status.is_ok() && written == 16)?;
    }
    Ok(result)
}

pub(super) fn connect(stream: &mut (impl Read + Write), password: &[u8; 8]) -> io::Result<Frame> {
    connect_checked(stream, password, None)
}

pub(super) fn connect_checked(
    stream: &mut (impl Read + Write),
    password: &[u8; 8],
    expected_name: Option<&[u8]>,
) -> io::Result<Frame> {
    negotiate(stream, password, expected_name, false)
}

pub(super) fn negotiate(
    stream: &mut (impl Read + Write),
    password: &[u8; 8],
    expected_name: Option<&[u8]>,
    preview: bool,
) -> io::Result<Frame> {
    require(&read::<12>(stream)? == VERSION)?;
    stream.write_all(VERSION)?;
    stream.flush()?;

    let [n] = read(stream)?;
    let mut offered = [0; 255];
    let types = &mut offered[..usize::from(n)];
    stream.read_exact(types)?;
    if !types.contains(&VNC_AUTH) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    stream.write_all(&[VNC_AUTH])?;
    stream.flush()?;
    let challenge = read(stream)?;
    stream.write_all(&answer(password, &challenge)?)?;
    stream.flush()?;
    if u32::from_be_bytes(read(stream)?) != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    stream.write_all(&[1])?; // ClientInit, shared
    stream.flush()?;
    let width = u16::from_be_bytes(read(stream)?);
    let height = u16::from_be_bytes(read(stream)?);
    require(valid_size(width.into(), height.into()))?;
    let pixels = usize::from(width) * usize::from(height);
    read::<16>(stream)?; // Server's default format is replaced below.
    // Only the synthetic probe checks the server's marker. It is never
    // displayed or used for authorization in the real viewer.
    if let Some(expected) = expected_name {
        let length = u32::from_be_bytes(read(stream)?) as usize;
        require(length <= 4096 && length == expected.len())?;
        let mut name = vec![0; length];
        stream.read_exact(&mut name)?;
        require(name == expected)?;
    } else {
        discard(stream, 4096)?;
    }

    // SetPixelFormat: true color, 32 bits, little endian RGBX. Unknown
    // pseudo-encodings are ignored by fixed-size servers.
    stream.write_all(&[
        0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0,
    ])?;
    if preview {
        // Watch pixels only. Never negotiate clipboard or send desktop input.
        stream.write_all(&[2, 0, 0, 3])?;
        for encoding in [ZRLE, 0, DESKTOP_SIZE] {
            stream.write_all(&encoding.to_be_bytes())?;
        }
    } else {
        encodings(stream, true, Encoding::default())?;
    }
    let frame = Frame {
        width,
        height,
        rgba: vec![0; pixels * 4],
        screen: None,
        painted: false,
        pixel_bytes: 0,
        compressed: false,
        zrle: Default::default(),
        resized: false,
    };
    frame.request_area(stream, false)?;
    Ok(frame)
}

/// While watching, let the server composite the guest pointer so we can
/// see activity even when the local mouse is outside the viewer.
pub(super) fn encodings(
    stream: &mut impl Write,
    controlling: bool,
    encoding: Encoding,
) -> io::Result<()> {
    let compressed = encoding == Encoding::Zrle;
    stream.write_all(&[2, 0, 0, 4 + u8::from(controlling) + u8::from(compressed)])?;
    if compressed {
        stream.write_all(&ZRLE.to_be_bytes())?;
    }
    stream.write_all(&0_i32.to_be_bytes())?; // Raw is always a legal fallback.
    stream.write_all(&0xc0a1e5ce_u32.to_be_bytes())?; // Extended Clipboard
    stream.write_all(&EXTENDED_DESKTOP_SIZE.to_be_bytes())?;
    stream.write_all(&DESKTOP_SIZE.to_be_bytes())?;
    if controlling {
        stream.write_all(&CURSOR.to_be_bytes())?;
    }
    Ok(())
}

impl Frame {
    fn request_area(&self, stream: &mut impl Write, incremental: bool) -> io::Result<()> {
        let [w1, w2] = self.width.to_be_bytes();
        let [h1, h2] = self.height.to_be_bytes();
        stream.write_all(&[3, incremental.into(), 0, 0, 0, 0, w1, w2, h1, h2])?;
        stream.flush()
    }

    pub(super) fn request(&self, stream: &mut impl Write) -> io::Result<()> {
        // TigerVNC responds to full requests with the current layout, so
        // only a real change of dimensions warrants another full request.
        self.request_area(stream, !self.resized)
    }

    /// Read one complete message. Only a FramebufferUpdate consumes our
    /// request. Any error is terminal, including a partial rectangle.
    #[cfg(test)]
    pub(super) fn update(&mut self, stream: &mut impl Read) -> io::Result<bool> {
        self.receive(stream, |_| Ok(()))
    }

    pub(super) fn receive(
        &mut self,
        stream: &mut impl Read,
        clipboard: impl FnOnce(&[u8]) -> io::Result<()>,
    ) -> io::Result<bool> {
        self.painted = false;
        self.pixel_bytes = 0;
        self.compressed = false;
        self.resized = false;
        match read(stream)? {
            [0] => {
                read::<1>(stream)?;
                let count = u16::from_be_bytes(read(stream)?);
                require(count <= MAX_RECTS)?;
                // Limit total work even when rectangles overlap.
                let mut remaining = self.rgba.len() * 2;
                let mut cursor_budget = 1024 * 1024;
                let mut layout = None;
                let mut extended = false;
                for i in 0..count {
                    let x = u16::from_be_bytes(read(stream)?);
                    let y = u16::from_be_bytes(read(stream)?);
                    let w = u16::from_be_bytes(read(stream)?);
                    let h = u16::from_be_bytes(read(stream)?);
                    let encoding = i32::from_be_bytes(read(stream)?);
                    match encoding {
                        CURSOR => {
                            // RFC 6143 §7.8.1. Keep the system pointer. Drain
                            // RGBX and the row-padded mask without touching
                            // the framebuffer, including a zero-sized cursor.
                            let (w, h) = (usize::from(w), usize::from(h));
                            require(w <= 4096 && h <= 4096)?;
                            let bytes = (4 * w + w.div_ceil(8)) * h;
                            require(bytes <= cursor_budget)?;
                            cursor_budget -= bytes;
                            let mut cursor = stream.take(bytes as u64);
                            require(io::copy(&mut cursor, &mut io::sink())? == bytes as u64)?;
                            continue;
                        }
                        EXTENDED_DESKTOP_SIZE => {
                            // A layout-only update can contain multiple
                            // replies. Allocate once for the final layout.
                            require(!self.painted && count <= 16)?;
                            extended = true;
                            if let Some(next) = extended_layout(stream, w, h, x == 1 && y != 0)? {
                                require(valid_size(w.into(), h.into()))?;
                                layout = Some(next);
                            }
                            continue;
                        }
                        DESKTOP_SIZE => {
                            require(!extended && i + 1 == count && valid_size(w.into(), h.into()))?;
                            layout = Some(Layout {
                                width: w,
                                height: h,
                                screen: None,
                            });
                            continue;
                        }
                        0 | ZRLE if !extended => {}
                        _ => return Err(ErrorKind::InvalidData.into()),
                    }
                    require(x < self.width && (1..=self.width - x).contains(&w))?;
                    require(y < self.height && (1..=self.height - y).contains(&h))?;
                    let stride = usize::from(self.width) * 4;
                    let row = usize::from(w) * 4;
                    let bytes = row * usize::from(h);
                    require(bytes <= remaining)?;
                    remaining -= bytes;
                    let start = usize::from(y) * stride + usize::from(x) * 4;
                    // A previous update can still be in flight after SetEncodings.
                    // Keep the inflater alive across Raw updates and resizes.
                    if encoding == ZRLE {
                        self.pixel_bytes += self.zrle.rectangle(
                            stream,
                            &mut self.rgba[start..],
                            stride,
                            usize::from(w),
                            usize::from(h),
                        )?;
                        self.compressed = true;
                    } else {
                        self.pixel_bytes += bytes;
                        if row == stride {
                            read_pixels(stream, &mut self.rgba[start..start + bytes])?;
                        } else {
                            for i in 0..usize::from(h) {
                                let at = start + i * stride;
                                read_pixels(stream, &mut self.rgba[at..at + row])?;
                            }
                        }
                    }
                    self.painted = true;
                }
                if let Some(Layout {
                    width,
                    height,
                    screen,
                }) = layout
                {
                    self.screen = screen;
                    if (width, height) != (self.width, self.height) {
                        self.width = width;
                        self.height = height;
                        self.rgba = vec![0; usize::from(width) * usize::from(height) * 4];
                        self.resized = true;
                        self.painted = false;
                    }
                }
                Ok(true)
            }
            [2] => Ok(false), // Bell
            [3] => {
                read::<3>(stream)?;
                let length = i32::from_be_bytes(read(stream)?);
                let size = length.unsigned_abs();
                require(length >= 0 || size >= 4)?;
                require(size <= if length < 0 { 131072 } else { 65536 })?;
                let mut body = vec![0; size as usize];
                stream.read_exact(&mut body)?;
                // Ignore unsolicited legacy clipboard broadcasts.
                if length < 0 {
                    clipboard(&body)?;
                }
                Ok(false)
            }
            _ => Err(ErrorKind::InvalidData.into()),
        }
    }
}

fn read_pixels(stream: &mut impl Read, area: &mut [u8]) -> io::Result<()> {
    stream.read_exact(area)?;
    for pixel in area.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    Ok(())
}

pub(super) fn pointer(stream: &mut impl Write, mask: u8, x: u16, y: u16) -> io::Result<()> {
    let [x1, x2] = x.to_be_bytes();
    let [y1, y2] = y.to_be_bytes();
    stream.write_all(&[5, mask, x1, x2, y1, y2])?;
    stream.flush()
}

pub(super) fn key(stream: &mut impl Write, down: bool, keysym: u32) -> io::Result<()> {
    let [a, b, c, d] = keysym.to_be_bytes();
    stream.write_all(&[4, down.into(), 0, 0, a, b, c, d])?;
    stream.flush()
}

#[cfg(test)]
#[path = "rfb/tests.rs"]
mod tests;
