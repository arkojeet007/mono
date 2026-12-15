// SPDX-License-Identifier: MPL-2.0
//! Offline guests only. Use the real viewer handshake and decode a framebuffer
//! without opening a window, sending input, printing pixels or saving images.
#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[allow(dead_code)]
#[path = "../src/cloud_desktop/rfb.rs"]
mod rfb;
#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[allow(dead_code)]
#[path = "../src/cloud_desktop/ticket.rs"]
mod ticket;

#[cfg(not(all(windows, feature = "cloud-bot-preview")))]
fn main() {
    panic!("Windows cloud-bot-preview only")
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
fn main() -> std::io::Result<()> {
    use std::{
        io::{self, ErrorKind, Read, Write},
        net::{Ipv4Addr, SocketAddrV4, TcpStream},
        time::{Duration, Instant},
    };
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let expected = match arguments.as_slice() {
        [name] if name == "alpha" || name == "shared" => b"Koru alpha".as_slice(),
        [name] if name == "beta" => b"Koru beta".as_slice(),
        _ => return Err(ErrorKind::InvalidInput.into()),
    };
    let mut input = String::new();
    io::stdin().take(1024).read_to_string(&mut input)?;
    let ticket = ticket::ticket(&input).ok_or(ErrorKind::InvalidData)?;
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, ticket.port);
    let mut stream = TcpStream::connect_timeout(&address.into(), Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(12)))?;
    stream.set_write_timeout(Some(Duration::from_secs(4)))?;
    stream.write_all(&ticket.nonce)?;
    let mut frame = rfb::connect_checked(&mut stream, &ticket.password, Some(expected))?;
    let deadline = Instant::now() + Duration::from_secs(12);
    for _ in 0..64 {
        if Instant::now() >= deadline {
            break;
        }
        if frame.receive(&mut stream, |_| Ok(()))? {
            if frame.painted {
                let mut out = io::stdout().lock();
                out.write_all(b"READY\n")?;
                out.flush()?;
                // Keep the attachment observable to the operator while it
                // checks exclusivity and closes the synthetic viewer.
                std::thread::sleep(Duration::from_secs(5));
                return Ok(());
            }
            frame.request(&mut stream)?;
        }
    }
    Err(ErrorKind::TimedOut.into())
}
