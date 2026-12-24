// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::io::{self, Cursor};

#[test]
fn indexing_budget_includes_bom_and_accepts_exactly_five_mib() {
    let mut bytes = vec![b'a'; MAX_INDEX_BYTES as usize];
    assert!(supported(&bytes));
    bytes[..3].copy_from_slice(b"\xef\xbb\xbf");
    assert!(supported(&bytes));
    bytes.push(b'a');
    assert!(!supported(&bytes));
}

#[test]
fn valid_text_has_no_editor_line_or_extension_requirement() {
    assert!(supported(b""));
    assert!(supported("\u{feff}日本語 e\u{301}\r\nالعربية\r".as_bytes()));
    assert!(supported(&vec![b'\n'; 2 * 1024 * 1024]));
    assert!(!supported(b"binary\0data"));
    assert!(!supported(&[0xff, 0xfe, b'a', 0]));
    assert!(!supported(&[0xf0, 0x9f, 0x98]));
}

struct CountingReader {
    read: usize,
}
impl Read for CountingReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        out.fill(b'a');
        self.read += out.len();
        Ok(out.len())
    }
}

#[test]
fn a_growing_stream_reads_only_the_budget_and_one_byte_of_evidence() {
    let mut reader = CountingReader { read: 0 };
    assert!(read_body(&mut reader, 1).unwrap().is_none());
    assert_eq!(reader.read as u64, MAX_INDEX_BYTES + 1);
}

#[test]
fn overbudget_metadata_skips_content_reading() {
    let mut reader = CountingReader { read: 0 };
    assert!(
        read_body(&mut reader, MAX_INDEX_BYTES + 1)
            .unwrap()
            .is_none()
    );
    assert_eq!(reader.read, 0);
}

#[test]
fn bounded_reader_keeps_raw_bytes_and_reports_io_errors() {
    let bytes = b"\xef\xbb\xbftext\r\nmore\nlast\r";
    assert_eq!(
        read_body(&mut Cursor::new(bytes), bytes.len() as u64)
            .unwrap()
            .unwrap(),
        bytes
    );
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "fixture"))
        }
    }
    assert_eq!(
        read_body(&mut Broken, 12).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[test]
fn publication_observation_includes_identity_metadata_and_availability_flags() {
    let observation = || Observation {
        identity: "file-a".into(),
        bytes: 12,
        modified: SystemTime::UNIX_EPOCH,
        attributes: 0x20,
        tag: 0,
    };
    let before = observation();
    assert_eq!(before, observation());
    let mut after = observation();
    after.identity = "file-b".into();
    assert_ne!(before, after);
    let mut after = observation();
    after.modified += std::time::Duration::from_secs(1);
    assert_ne!(before, after);
    let mut after = observation();
    after.bytes += 1;
    assert_ne!(before, after);
    let mut after = observation();
    after.attributes |= 0x1000;
    assert_ne!(before, after);
    assert_ne!(revision(&before), revision(&after));
    let mut after = observation();
    after.identity = "replacement".into();
    assert_ne!(revision(&before), revision(&after));
    let mut after = observation();
    after.tag = 0x9000_001A;
    assert_ne!(revision(&before), revision(&after));
}
