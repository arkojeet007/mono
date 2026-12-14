// SPDX-License-Identifier: MPL-2.0
//! RFB 3.8 for the fixed-size TigerVNC desktop over Koru's private transport.
//! The peer paints the cursor. Only Raw is negotiated, so the client needs
//! neither a decompressor nor the guest's clipboard or filesystem.
use std::io::{self, ErrorKind, Read, Write};
use windows::{
    Win32::Security::Cryptography::{
        BCRYPT_DES_ECB_ALG_HANDLE, BCRYPT_KEY_HANDLE, BCryptEncrypt, BCryptGenerateSymmetricKey,
    },
    core::Owned,
};

const VERSION: &[u8; 12] = b"RFB 003.008\n";
const VNC_AUTH: u8 = 2;
const MAX_EDGE: u16 = 4096;
const MAX_PIXELS: usize = 4096 * 2160;
const MAX_RECTS: u16 = 8192;

pub(super) struct Frame {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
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
    require((1..=MAX_EDGE).contains(&width) && (1..=MAX_EDGE).contains(&height))?;
    let pixels = usize::from(width) * usize::from(height);
    require(pixels <= MAX_PIXELS)?;
    read::<16>(stream)?; // Server's default format is replaced below.
    discard(stream, 4096)?; // The desktop name is untrusted and never displayed.

    // SetPixelFormat: true color, 32 bits, little endian RGBX. SetEncodings: Raw.
    stream.write_all(&[
        0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0, 2, 0, 0, 1, 0, 0, 0, 0,
    ])?;
    let frame = Frame {
        width,
        height,
        rgba: vec![0; pixels * 4],
    };
    frame.request_area(stream, false)?;
    Ok(frame)
}

impl Frame {
    fn request_area(&self, stream: &mut impl Write, incremental: bool) -> io::Result<()> {
        let [w1, w2] = self.width.to_be_bytes();
        let [h1, h2] = self.height.to_be_bytes();
        stream.write_all(&[3, incremental.into(), 0, 0, 0, 0, w1, w2, h1, h2])?;
        stream.flush()
    }

    pub(super) fn request(&self, stream: &mut impl Write) -> io::Result<()> {
        self.request_area(stream, true)
    }

    /// Read one complete message. Only a FramebufferUpdate consumes our
    /// request. Any error is terminal, including a partial rectangle.
    pub(super) fn update(&mut self, stream: &mut impl Read) -> io::Result<bool> {
        match read(stream)? {
            [0] => {
                read::<1>(stream)?;
                let count = u16::from_be_bytes(read(stream)?);
                require(count <= MAX_RECTS)?;
                // Limit total work even when rectangles overlap.
                let mut remaining = self.rgba.len() * 2;
                for _ in 0..count {
                    let x = u16::from_be_bytes(read(stream)?);
                    let y = u16::from_be_bytes(read(stream)?);
                    let w = u16::from_be_bytes(read(stream)?);
                    let h = u16::from_be_bytes(read(stream)?);
                    require(i32::from_be_bytes(read(stream)?) == 0)?;
                    require(x < self.width && (1..=self.width - x).contains(&w))?;
                    require(y < self.height && (1..=self.height - y).contains(&h))?;
                    let stride = usize::from(self.width) * 4;
                    let row = usize::from(w) * 4;
                    let bytes = row * usize::from(h);
                    require(bytes <= remaining)?;
                    remaining -= bytes;
                    let start = usize::from(y) * stride + usize::from(x) * 4;
                    if row == stride {
                        read_pixels(stream, &mut self.rgba[start..start + bytes])?;
                    } else {
                        for i in 0..usize::from(h) {
                            let at = start + i * stride;
                            read_pixels(stream, &mut self.rgba[at..at + row])?;
                        }
                    }
                }
                Ok(true)
            }
            [2] => Ok(false), // Bell
            [3] => {
                read::<3>(stream)?;
                discard(stream, 65536)?; // ServerCutText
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
mod tests;
