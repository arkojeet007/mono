// SPDX-License-Identifier: MPL-2.0
use super::*;

fn connected() -> Transfer {
    let mut t = Transfer::default();
    let mut reply = vec![];
    let mut caps = (CAPS | REQUEST | NOTIFY | PROVIDE | TEXT)
        .to_be_bytes()
        .to_vec();
    caps.extend([0; 4]);
    t.receive(&caps, &mut reply);
    assert!(t.supported());
    assert_eq!(&reply[12..], &[0; 4]);
    t
}

#[test]
fn copy_requires_a_fresh_notification_and_consumes_just_one_reply() {
    let mut t = connected();
    let mut wire = vec![];
    assert!(Transfer::paste("Koru 🥝\n東京", &mut wire));
    let notify = &wire[8..12];
    let provide = &wire[20..];
    let mut reply = vec![];
    assert!(t.receive(notify, &mut reply).is_none());
    assert!(t.receive(provide, &mut reply).is_none());
    assert!(reply.is_empty());
    t.copy(3);
    assert!(t.receive(provide, &mut reply).is_none());
    assert!(t.receive(notify, &mut reply).is_none());
    assert_eq!(&reply[8..], &(REQUEST | TEXT).to_be_bytes());
    assert_eq!(
        t.receive(provide, &mut reply),
        Some((3, "Koru 🥝\r\n東京".into()))
    );
    assert!(t.receive(provide, &mut reply).is_none());
}

#[test]
fn watch_blur_timeout_and_peer_request_cannot_sync() {
    let mut t = connected();
    for cancel in [true, false] {
        t.copy(2);
        if cancel {
            t.cancel()
        } else {
            t.pending.as_mut().unwrap().started -= Duration::from_secs(4);
        }
        let mut out = vec![];
        for f in [REQUEST | TEXT, NOTIFY | TEXT, PROVIDE | TEXT] {
            assert!(t.receive(&f.to_be_bytes(), &mut out).is_none());
        }
        assert!(out.is_empty());
    }
}

#[test]
fn tiger_sync_flush_is_complete_without_a_zlib_end_marker() {
    // Synthetic text copied from the pilot's Xtigervnc into the test receiver.
    let wire = [
        0x78, 0x9c, 0x62, 0x60, 0x60, 0x90, 0x08, 0x49, 0x2d, 0x2e, 0xe1, 0xe5, 0xf2, 0xce, 0x2f,
        0x2a, 0x55, 0xf8, 0x30, 0x7f, 0xe9, 0x44, 0x5e, 0xae, 0x67, 0x73, 0x37, 0x3e, 0xd9, 0xb5,
        0x86, 0x01, 0x00, 0x00, 0x00, 0xff, 0xff,
    ];
    assert_eq!(decode(&wire).unwrap(), "Test\r\nKoru 🥑\r\n東京");
    assert!(decode(&wire[..wire.len() - 1]).is_none());
}

#[test]
fn reject_oversized_or_invalid_text() {
    for text in ["", "a\0b", &"a".repeat(LIMIT), &"\n".repeat(LIMIT / 2)] {
        let mut out = vec![];
        assert!(!Transfer::paste(text, &mut out));
        assert!(out.is_empty());
    }
    assert_eq!(decode(&[1, 2, 3]), None);
    let mut bomb = ZlibEncoder::new(Vec::new(), Compression::fast());
    bomb.write_all(&vec![0; LIMIT * 3]).unwrap();
    assert_eq!(decode(&bomb.finish().unwrap()), None);
}
