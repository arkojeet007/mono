// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::io::Cursor;

struct Wire {
    input: Cursor<Vec<u8>>,
    output: Vec<u8>,
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Exercise arbitrary transport fragmentation.
        let n = buf.len().min(3);
        self.input.read(&mut buf[..n])
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.output.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn server(width: u16, height: u16) -> Wire {
    let mut bytes = VERSION.to_vec();
    bytes.extend([2, 1, 2]); // None and VncAuth
    bytes.extend(0..16); // challenge
    bytes.extend([0; 4]); // success
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]);
    bytes.extend([0, 0, 0, 4]);
    bytes.extend(b"test");
    Wire {
        input: Cursor::new(bytes),
        output: Vec::new(),
    }
}

#[test]
fn offline_framebuffer_probe_rejects_a_sibling_desktop() {
    assert!(connect_checked(&mut server(4, 4), b"aaaabbbb", Some(b"test")).is_ok());
    for name in [b"beta".as_slice(), b"longer"] {
        assert!(connect_checked(&mut server(4, 4), b"aaaabbbb", Some(name)).is_err());
    }
}

#[test]
fn pane_requests_only_zrle_raw_and_desktop_size() {
    let mut wire = server(1280, 800);
    negotiate(&mut wire, b"aaaabbbb", None, true).unwrap();
    assert_eq!(
        &wire.output[50..],
        &[
            2, 0, 0, 3, 0, 0, 0, 16, 0, 0, 0, 0, 255, 255, 255, 33, 3, 0, 0, 0, 0, 0, 5, 0, 3, 32
        ]
    );
}

#[test]
fn authenticates_and_requests_zrle_first_with_raw_fallback() {
    let mut wire = server(1280, 800);
    let frame = connect(&mut wire, b"aaaabbbb").unwrap();
    assert_eq!((frame.width, frame.height), (1280, 800));
    assert_eq!(wire.input.position() as usize, wire.input.get_ref().len());
    let mut expected = VERSION.to_vec();
    expected.push(2);
    // DES-ECB with the independently bit-reversed key 8686868646464646.
    expected.extend(0x79eb10838019136d027323bec93439ea_u128.to_be_bytes());
    expected.push(1);
    expected.extend([
        0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0,
    ]);
    expected.extend([2, 0, 0, 6, 0, 0, 0, 16, 0, 0, 0, 0]);
    expected.extend(0xc0a1e5ce_u32.to_be_bytes());
    expected.extend((-308_i32).to_be_bytes());
    expected.extend((-223_i32).to_be_bytes());
    expected.extend((-239_i32).to_be_bytes());
    expected.extend([3, 0, 0, 0, 0, 0, 5, 0, 3, 32]);
    assert_eq!(wire.output, expected);
    let mut incremental = Vec::new();
    frame.request(&mut incremental).unwrap();
    assert_eq!(incremental, [3, 1, 0, 0, 0, 0, 5, 0, 3, 32]);
}

#[test]
fn never_falls_back_to_none_or_continues_a_failed_handshake() {
    let mut wire = server(2, 2);
    wire.input.get_mut()[12] = 1;
    assert!(
        matches!(connect(&mut wire, b"aaaabbbb"), Err(e) if e.kind()==ErrorKind::PermissionDenied)
    );
    assert_eq!(wire.output.as_slice(), VERSION);

    let mut wire = server(2, 2);
    wire.input.get_mut()[34] = 1;
    assert!(
        matches!(connect(&mut wire, b"aaaabbbb"), Err(e) if e.kind()==ErrorKind::PermissionDenied)
    );
    assert_eq!(wire.output.len(), 12 + 1 + 16);
    let mut wire = server(2, 2);
    wire.input.get_mut()[10] = b'3';
    assert!(connect(&mut wire, b"aaaabbbb").is_err());
    assert!(wire.output.is_empty());
}

#[test]
fn rejects_invalid_dimensions_and_oversized_server_name() {
    for (w, h) in [(0, 2), (2, 0), (u16::MAX, 1), (4096, 4096)] {
        assert!(
            matches!(connect(&mut server(w,h), b"aaaabbbb"), Err(e) if e.kind()==ErrorKind::InvalidData)
        );
    }
    let mut wire = server(2, 2);
    wire.input.get_mut()[55..59].copy_from_slice(&4097_u32.to_be_bytes());
    assert!(matches!(connect(&mut wire, b"aaaabbbb"), Err(e) if e.kind()==ErrorKind::InvalidData));
}

fn frame() -> Frame {
    Frame {
        width: 2,
        height: 2,
        rgba: vec![0; 16],
        screen: None,
        painted: false,
        pixel_bytes: 0,
        compressed: false,
        zrle: Default::default(),
        resized: false,
    }
}

#[test]
fn local_cursor_shape_does_not_repaint_the_desktop_or_consume_the_next_frame() {
    let mut frame = frame();
    let mut shape = vec![0, 0, 0, 1, 0, 3, 0, 1, 0, 9, 0, 2];
    shape.extend(CURSOR.to_be_bytes());
    shape.extend([127; 9 * 2 * 4 + 2 * 2]);
    assert!(frame.update(&mut &shape[..shape.len() - 1]).is_err());
    shape.extend([
        0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 10, 20, 30, 0,
    ]);
    let mut stream = shape.as_slice();
    assert!(frame.update(&mut stream).unwrap());
    assert!(!frame.painted);
    assert_eq!(frame.rgba, [0; 16]);
    assert!(frame.update(&mut stream).unwrap());
    assert!(frame.painted);
    assert_eq!(frame.rgba[..4], [10, 20, 30, 255]);
    assert!(stream.is_empty());
}

#[test]
fn watching_returns_pointer_drawing_to_the_server() {
    let mut watch = Vec::new();
    encodings(&mut watch, false, Encoding::Raw).unwrap();
    assert_eq!(watch[..4], [2, 0, 0, 4]);
    assert_eq!(watch.len(), 20);
    assert_eq!(watch[16..], DESKTOP_SIZE.to_be_bytes());
}

#[test]
fn compression_preference_preserves_cursor_and_clipboard_negotiation() {
    for control in [true, false] {
        let mut raw = Vec::new();
        let mut compressed = Vec::new();
        encodings(&mut raw, control, Encoding::Raw).unwrap();
        encodings(&mut compressed, control, Encoding::Zrle).unwrap();
        assert_eq!(compressed[3], raw[3] + 1);
        assert_eq!(compressed[4..8], 16_i32.to_be_bytes());
        assert_eq!(compressed[8..], raw[4..]);
    }
}

#[derive(Default)]
struct ZrleServer {
    stream: Option<flate2::write::ZlibEncoder<Vec<u8>>>,
}

impl ZrleServer {
    fn send(&mut self, f: &mut Frame, data: &[u8]) -> io::Result<bool> {
        let encoder = self
            .stream
            .get_or_insert_with(|| flate2::write::ZlibEncoder::new(Vec::new(), Default::default()));
        let start = encoder.get_ref().len();
        encoder.write_all(data)?;
        encoder.flush()?;
        let chunk = &encoder.get_ref()[start..];
        let mut msg = vec![0, 0, 0, 1, 0, 0, 0, 0];
        msg.extend(f.width.to_be_bytes());
        msg.extend(f.height.to_be_bytes());
        msg.extend(ZRLE.to_be_bytes());
        msg.extend((chunk.len() as u32).to_be_bytes());
        msg.extend(chunk);
        f.update(&mut Wire {
            input: Cursor::new(msg),
            output: vec![],
        })
    }
}

#[test]
fn zrle_stream_survives_raw_fallback_and_resize_with_partial_edge_tiles() {
    let mut server = ZrleServer::default();
    let mut f = frame();
    let a = [1, 2, 3, 255];
    let b = [4, 5, 6, 255];
    for (tile, expected) in [
        (vec![0, 1, 2, 3, 4, 5, 6, 4, 5, 6, 1, 2, 3], [a, b, b, a]),
        (vec![2, 1, 2, 3, 4, 5, 6, 0x40, 0x80], [a, b, b, a]),
        (vec![3, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0x10, 0x40], [a, b, b, a]),
        (
            vec![5, 1, 2, 3, 4, 5, 6, 7, 8, 9, 1, 1, 1, 2, 2, 2, 0x01, 0x10],
            [a, b, b, a],
        ),
        (vec![128, 1, 2, 3, 2, 4, 5, 6, 0], [a, a, a, b]),
        (vec![130, 1, 2, 3, 4, 5, 6, 0, 129, 1, 0], [a, b, b, a]),
    ] {
        assert!(server.send(&mut f, &tile).unwrap());
        assert!(f.compressed);
        assert_eq!(f.rgba, expected.concat());
    }
    let raw = [0, 0, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0, 4, 5, 6, 0];
    assert!(f.update(&mut raw.as_slice()).unwrap());
    assert!(!f.compressed);
    assert_eq!(f.pixel_bytes, 4);
    assert!(f.update(&mut extended(0, 0, 65, 4).as_slice()).unwrap());
    assert!(
        server
            .send(&mut f, &[128, 1, 2, 3, 255, 0, 1, 4, 5, 6])
            .unwrap()
    );
    for row in f.rgba.chunks_exact(65 * 4) {
        assert_eq!(row[..64 * 4], a.repeat(64));
        assert_eq!(row[64 * 4..], b);
    }
}

#[test]
fn zrle_rejects_malformed_or_excess_data() {
    for bad in [
        vec![17],
        vec![127],
        vec![129],
        vec![1, 0, 1],
        vec![1, 0, 1, 2, 3],
        vec![128, 1, 2, 3, 4],
        vec![130, 0, 1, 2, 3, 4, 5, 2],
        vec![3, 0, 1, 2, 3, 4, 5, 6, 7, 8, 0xff, 0],
        vec![0; 4096],
    ] {
        assert!(ZrleServer::default().send(&mut frame(), &bad).is_err());
    }
    let oversized = [
        0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 16, 255, 255, 255, 255,
    ];
    assert_eq!(
        frame()
            .update(&mut oversized.as_slice())
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
}

fn extended(reason: u8, status: u8, width: u16, height: u16) -> Vec<u8> {
    let mut packet = vec![0, 0, 0, 1, 0, reason, 0, status];
    packet.extend(width.to_be_bytes());
    packet.extend(height.to_be_bytes());
    packet.extend((-308_i32).to_be_bytes());
    packet.extend([1, 0, 0, 0, 1, 2, 3, 4, 0, 0, 0, 0]);
    packet.extend(width.to_be_bytes());
    packet.extend(height.to_be_bytes());
    packet.extend([5, 6, 7, 8]);
    packet
}

#[test]
fn resize_requires_announcement_and_keeps_screen_identity_and_flags() {
    let mut frame = frame();
    assert!(frame.screen.is_none());
    assert!(frame.update(&mut extended(0, 0, 2, 2).as_slice()).unwrap());
    assert!(!frame.painted);
    let screen = frame.screen.unwrap();
    let mut request = Vec::new();
    for (w, h) in [
        (2, 2),
        (0, 900),
        (1600, 0),
        (4097, 1),
        (4096, 2161),
        (u32::MAX, u32::MAX),
    ] {
        assert!(!screen.resize(&mut request, w, h).unwrap());
    }
    assert!(request.is_empty());
    assert!(screen.resize(&mut request, 3840, 2160).unwrap());
    assert_eq!(
        request,
        [
            251, 0, 15, 0, 8, 112, 1, 0, 1, 2, 3, 4, 0, 0, 0, 0, 15, 0, 8, 112, 5, 6, 7, 8
        ]
    );
    assert_eq!((frame.width, frame.height), (2, 2));
}

#[test]
fn a_changed_size_requests_one_full_repaint_without_an_announcement_loop() {
    let mut frame = frame();
    frame.update(&mut extended(1, 0, 3, 1).as_slice()).unwrap();
    assert_eq!((frame.width, frame.height, frame.rgba.len()), (3, 1, 12));
    assert!(!frame.painted);
    let mut request = Vec::new();
    frame.request(&mut request).unwrap();
    assert_eq!(request, [3, 0, 0, 0, 0, 0, 0, 3, 0, 1]);
    frame.update(&mut extended(0, 0, 3, 1).as_slice()).unwrap();
    request.clear();
    frame.request(&mut request).unwrap();
    assert_eq!(request, [3, 1, 0, 0, 0, 0, 0, 3, 0, 1]);
    let raw = [0, 0, 0, 1, 0, 2, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 9, 8, 7, 0];
    assert!(frame.update(&mut raw.as_slice()).unwrap());
    assert!(frame.painted);
    assert_eq!(frame.rgba[8..], [9, 8, 7, 255]);
}

#[test]
fn denied_resize_preserves_old_pixels_and_consumes_undefined_layout_fields() {
    let mut frame = frame();
    frame.update(&mut extended(0, 0, 2, 2).as_slice()).unwrap();
    frame.rgba.fill(42);
    let previous = frame.screen;
    let mut packet = extended(1, 1, 0, 0);
    packet.push(2);
    let mut input = packet.as_slice();
    assert!(frame.update(&mut input).unwrap());
    assert_eq!(frame.screen, previous);
    assert_eq!(frame.rgba, [42; 16]);
    assert!(!frame.painted && !frame.resized);
    assert!(!frame.update(&mut input).unwrap());
    assert!(input.is_empty());
}

#[test]
fn legacy_and_multi_head_layouts_scale_without_replacing_the_screen_configuration() {
    let mut frame = frame();
    let mut packet = extended(0, 0, 2, 2);
    packet[16] = 2;
    packet[29] = 1;
    packet.extend([4, 3, 2, 1, 0, 1, 0, 0, 0, 1, 0, 2, 0, 0, 0, 0]);
    assert!(frame.update(&mut packet.as_slice()).unwrap());
    assert!(frame.screen.is_none());
    let mut legacy = vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 3];
    legacy.extend((-223_i32).to_be_bytes());
    assert!(frame.update(&mut legacy.as_slice()).unwrap());
    assert_eq!((frame.width, frame.height), (4, 3));
    assert!(frame.screen.is_none() && frame.resized && !frame.painted);
}

#[test]
fn rejects_oversized_layouts_and_offscreen_heads_before_reallocation() {
    let mut frame = frame();
    let mut offscreen = extended(0, 0, 2, 2);
    offscreen[25] = 1;
    let mut legacy = vec![0, 0, 0, 1, 0, 0, 0, 0, 255, 255, 255, 255];
    legacy.extend((-223_i32).to_be_bytes());
    for msg in [
        legacy,
        offscreen,
        extended(1, 0, 4096, 2161),
        extended(2, 0, 0, 0),
    ] {
        assert_eq!(
            frame.update(&mut msg.as_slice()).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(frame.rgba.len(), 16);
    }
}

#[test]
fn ignores_bell_and_clipboard_then_composites_overlapping_rectangles() {
    let mut bytes = vec![2, 3, 0, 0, 0, 0, 0, 0, 2, b'o', b'k'];
    bytes.extend([0, 0, 0, 2]);
    bytes.extend([0, 0, 0, 0, 0, 2, 0, 2, 0, 0, 0, 0]);
    bytes.extend([1, 2, 3, 0].repeat(4));
    bytes.extend([0, 1, 0, 0, 0, 1, 0, 2, 0, 0, 0, 0]);
    bytes.extend([4, 5, 6, 7, 8, 9, 10, 11]);
    let mut input = bytes.as_slice();
    let mut frame = frame();
    assert!(!frame.update(&mut input).unwrap());
    assert!(!frame.update(&mut input).unwrap());
    assert!(frame.update(&mut input).unwrap());
    assert_eq!(
        frame.rgba,
        [1, 2, 3, 255, 4, 5, 6, 255, 1, 2, 3, 255, 8, 9, 10, 255]
    );
    assert!(input.is_empty());
}

#[test]
fn extended_clipboard_reads_exactly_one_message() {
    let mut f = frame();
    let packet = [3, 0, 0, 0, 255, 255, 255, 252, 8, 0, 0, 1, 2];
    let mut stream = packet.as_slice();
    let mut received = Vec::new();
    let updated = f
        .receive(&mut stream, |body| {
            received.extend_from_slice(body);
            Ok(())
        })
        .unwrap();
    assert!(!updated);
    assert_eq!(received, [8, 0, 0, 1]);
    assert_eq!(stream, [2]);
}

#[test]
fn malformed_updates_are_terminal() {
    for msg in [
        vec![255],
        vec![3, 0, 0, 0, 255, 255, 255, 255],
        vec![0, 0, 255, 255],
        vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 1], // unsupported encoding
        vec![0, 0, 0, 1, 255, 255, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0],
        vec![0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 2, 0, 0, 0, 0],
        vec![0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0],
    ] {
        assert_eq!(
            frame().update(&mut msg.as_slice()).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
    }
    let short = [0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 2, 3];
    assert_eq!(
        frame().update(&mut short.as_slice()).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
}

#[test]
fn pointer_and_key_events_preserve_mask_and_network_byte_order() {
    let mut output = Vec::new();
    pointer(&mut output, 5, 0x123, 0x234).unwrap();
    key(&mut output, true, 0x0101f34e).unwrap();
    key(&mut output, false, 0xff0d).unwrap();
    assert_eq!(
        output,
        [
            5, 5, 1, 35, 2, 52, 4, 1, 0, 0, 1, 1, 0xf3, 0x4e, 4, 0, 0, 0, 0, 0, 0xff, 0x0d
        ]
    );
}
