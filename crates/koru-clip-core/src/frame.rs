// SPDX-License-Identifier: MPL-2.0

//! Native-messaging framing (`web-clip-v1` §1): a 32-bit length in the
//! computer's native byte order, then that many bytes of UTF-8 JSON.
//!
//! **The length is checked before anything is read**, so a sender that
//! claims a gigabyte costs four bytes, not an allocation.

use std::io::{self, Read, Write};

use serde::Serialize;

/// Every message is at most this long, in both directions.
pub const MAX_MESSAGE_BYTES: usize = 512 * 1024;

/// Why a frame could not be read.
#[derive(Debug)]
pub enum FrameError {
    /// The length said more than [`MAX_MESSAGE_BYTES`]. A fault in the
    /// sender: answered `error` `protocol`, then the port is closed.
    TooLong(u32),
    /// The stream ended inside a frame, or could not be read.
    Io(io::Error),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLong(length) => write!(f, "a message of {length} bytes is over the limit"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Read one message's bytes. `Ok(None)` is the stream closed cleanly between
/// messages, which is how the browser says the port is gone.
pub fn read(reader: &mut impl Read) -> Result<Option<Vec<u8>>, FrameError> {
    let mut length = [0u8; 4];
    if !read_all_or_none(reader, &mut length)? {
        return Ok(None);
    }
    let length = u32::from_ne_bytes(length);
    if length as usize > MAX_MESSAGE_BYTES {
        return Err(FrameError::TooLong(length));
    }
    let mut body = vec![0u8; length as usize];
    reader.read_exact(&mut body).map_err(FrameError::Io)?;
    Ok(Some(body))
}

/// Fill `buffer`, or report that the stream ended before its first byte.
fn read_all_or_none(reader: &mut impl Read, buffer: &mut [u8]) -> Result<bool, FrameError> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) if filled == 0 => return Ok(false),
            Ok(0) => {
                return Err(FrameError::Io(io::Error::from(
                    io::ErrorKind::UnexpectedEof,
                )));
            }
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(FrameError::Io(error)),
        }
    }
    Ok(true)
}

/// Encode one message as a frame. A message over the limit is a fault in
/// this helper, refused here rather than sent for the browser to refuse.
pub fn encode(message: &impl Serialize) -> io::Result<Vec<u8>> {
    let body = serde_json::to_vec(message).map_err(io::Error::other)?;
    if body.len() > MAX_MESSAGE_BYTES {
        return Err(io::Error::other("an outgoing message is over the limit"));
    }
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_ne_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// Write one message and flush it: the browser reads a frame only when it
/// has all of it.
pub fn write(writer: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    writer.write_all(&encode(message)?)?;
    writer.flush()
}
