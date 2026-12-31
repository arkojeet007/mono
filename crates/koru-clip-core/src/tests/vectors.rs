// SPDX-License-Identifier: MPL-2.0

//! The contract's vectors (`contracts/vectors/web-clip-v1/`), read as the
//! extension's tests read them, so both sides are held to the same bytes.

use serde_json::Value;

use crate::assembly::{
    self, Assembly, MAX_ADDRESS_BYTES, MAX_CHUNK_PAYLOAD_BYTES, MAX_MARKDOWN_BYTES,
    MAX_PICTURE_LIST_BYTES, MAX_PICTURES,
};
use crate::contract::{self, Code, Commit, FromExtension, MAX_RECHECK};
use crate::frame::{self, FrameError, MAX_MESSAGE_BYTES};

const MESSAGES: &str = include_str!("../../../../contracts/vectors/web-clip-v1/messages.json");
const CHUNKS: &str = include_str!("../../../../contracts/vectors/web-clip-v1/chunks.json");
const FRAMING: &str = include_str!("../../../../contracts/vectors/web-clip-v1/framing.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("a vector file is JSON")
}

fn code(name: &str) -> Code {
    serde_json::from_value(Value::String(name.to_owned())).expect("a contract code")
}

fn cases<'a>(file: &'a Value, key: &str) -> &'a Vec<Value> {
    file[key].as_array().expect("a list of cases")
}

#[test]
fn every_message_from_the_extension_decodes_or_is_refused_as_its_vector_says() {
    let file = parse(MESSAGES);
    for case in cases(&file, "from_extension") {
        let name = case["case"].as_str().unwrap();
        let body = serde_json::to_vec(&case["json"]).unwrap();
        let decoded = contract::decode_from_extension(&body);
        if case["valid"].as_bool().unwrap() {
            let message = decoded.unwrap_or_else(|code| panic!("{name}: refused {code:?}"));
            let again = serde_json::to_vec(&message).unwrap();
            assert_eq!(
                contract::decode_from_extension(&again).unwrap(),
                message,
                "{name}: does not survive its own encoding"
            );
        } else {
            assert_eq!(
                decoded.err(),
                Some(code(case["expect_code"].as_str().unwrap())),
                "{name}"
            );
        }
    }
}

/// The helper's messages are pinned more tightly: what this crate writes is
/// byte-for-byte the shape the extension's tests read.
#[test]
fn every_message_from_the_helper_is_written_exactly_as_its_vector() {
    let file = parse(MESSAGES);
    for case in cases(&file, "from_helper") {
        let name = case["case"].as_str().unwrap();
        let body = serde_json::to_vec(&case["json"]).unwrap();
        let decoded = contract::decode_from_helper(&body);
        if case["valid"].as_bool().unwrap() {
            let message = decoded.unwrap_or_else(|code| panic!("{name}: refused {code:?}"));
            assert_eq!(
                serde_json::to_value(&message).unwrap(),
                case["json"],
                "{name}: written differently from its vector"
            );
        } else {
            assert!(decoded.is_err(), "{name}: decoded a refused message");
        }
    }
}

/// Run one chunk sequence through an [`Assembly`], as the helper's reader
/// does: the first refusal ends it.
fn run(messages: &[Value]) -> Result<assembly::Capture, Code> {
    let mut assembly: Option<Assembly> = None;
    for message in messages {
        let body = serde_json::to_vec(message).unwrap();
        match contract::decode_from_extension(&body)? {
            FromExtension::Begin(begin) => assembly = Some(Assembly::new(begin)),
            FromExtension::Chunk(chunk) => {
                assembly.as_mut().ok_or(Code::Protocol)?.chunk(&chunk)?;
            }
            other => panic!("not a chunk sequence: {other:?}"),
        }
    }
    let assembly = assembly.ok_or(Code::Protocol)?;
    let clip_id = assembly.clip_id();
    assembly.finish(Commit {
        clip_id,
        sent: Vec::new(),
        left_out: Vec::new(),
        closed_early: false,
    })
}

#[test]
fn every_chunk_sequence_reassembles_or_is_refused_as_its_vector_says() {
    let file = parse(CHUNKS);
    for case in cases(&file, "sequences") {
        let name = case["case"].as_str().unwrap();
        let outcome = run(case["messages"].as_array().unwrap());
        if !case["valid"].as_bool().unwrap() {
            assert_eq!(
                outcome.err(),
                Some(code(case["expect_code"].as_str().unwrap())),
                "{name}"
            );
            continue;
        }
        let capture = outcome.unwrap_or_else(|code| panic!("{name}: refused {code:?}"));
        let expect = &case["expect"];
        if let Some(markdown) = expect.get("markdown") {
            assert_eq!(capture.markdown, markdown.as_str().unwrap(), "{name}");
        }
        if let Some(pictures) = expect.get("pictures") {
            let listed: Vec<_> = capture.listed.values().cloned().collect();
            assert_eq!(serde_json::to_value(listed).unwrap(), *pictures, "{name}");
        }
        if let Some(unlisted) = expect.get("unlisted") {
            let unlisted: Vec<u32> = serde_json::from_value(unlisted.clone()).unwrap();
            let missing: Vec<u32> = (0..capture.begin.picture_count)
                .filter(|index| !capture.listed.contains_key(index))
                .collect();
            assert_eq!(missing, unlisted, "{name}");
        }
    }
}

#[test]
fn the_limits_are_the_contracts() {
    let file = parse(FRAMING);
    let limits = &file["limits"];
    let limit = |key: &str| limits[key].as_u64().unwrap() as usize;
    assert_eq!(limit("max_message_bytes"), MAX_MESSAGE_BYTES);
    assert_eq!(limit("max_chunk_payload_bytes"), MAX_CHUNK_PAYLOAD_BYTES);
    assert_eq!(limit("max_markdown_bytes"), MAX_MARKDOWN_BYTES);
    assert_eq!(limit("max_pictures"), MAX_PICTURES as usize);
    assert_eq!(limit("max_address_bytes"), MAX_ADDRESS_BYTES);
    assert_eq!(limit("max_picture_list_bytes"), MAX_PICTURE_LIST_BYTES);
    assert_eq!(limit("max_recheck"), MAX_RECHECK);
    // A full chunk, base64 and all, fits one message with room to spare.
    let full = contract::Chunk {
        clip_id: uuid::Uuid::nil(),
        part: contract::Part::Markdown,
        index: None,
        seq: u32::MAX,
        data: "A".repeat(MAX_CHUNK_PAYLOAD_BYTES.div_ceil(3) * 4),
        last: true,
    };
    assert!(frame::encode(&FromExtension::Chunk(full)).is_ok());
}

#[cfg(target_endian = "little")]
#[test]
fn a_frame_is_its_vector() {
    let file = parse(FRAMING);
    let f1 = &cases(&file, "frames")[0];
    let body = f1["json"].as_str().unwrap();
    let message = contract::decode_from_extension(body.as_bytes()).unwrap();
    let frame = frame::encode(&message).unwrap();
    let hex: String = frame.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(hex, f1["frame_le_hex"].as_str().unwrap());
    let read = frame::read(&mut frame.as_slice()).unwrap();
    assert_eq!(read.as_deref(), Some(body.as_bytes()));
}

#[test]
fn a_length_over_the_limit_is_refused_before_anything_is_read() {
    let file = parse(FRAMING);
    let f2 = &cases(&file, "frames")[1];
    let length = f2["length"].as_u64().unwrap() as u32;
    let header = length.to_ne_bytes();
    assert!(matches!(
        frame::read(&mut header.as_slice()),
        Err(FrameError::TooLong(found)) if found == length
    ));
}

#[test]
fn a_port_closed_between_messages_is_not_an_error() {
    assert!(matches!(frame::read(&mut [].as_slice()), Ok(None)));
    assert!(matches!(
        frame::read(&mut [1u8, 0].as_slice()),
        Err(FrameError::Io(_))
    ));
}

#[test]
fn markdown_past_its_limit_is_too_large_as_it_arrives() {
    let file = parse(CHUNKS);
    let begin = &cases(&file, "sequences")[0]["messages"][0];
    let FromExtension::Begin(begin) =
        contract::decode_from_extension(&serde_json::to_vec(begin).unwrap()).unwrap()
    else {
        panic!("K1 starts with begin");
    };
    let clip_id = begin.clip_id;
    let mut assembly = Assembly::new(begin);
    let full = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        vec![b'a'; MAX_CHUNK_PAYLOAD_BYTES],
    );
    let per_limit = MAX_MARKDOWN_BYTES / MAX_CHUNK_PAYLOAD_BYTES;
    for seq in 0..per_limit as u32 {
        let chunk = contract::Chunk {
            clip_id,
            part: contract::Part::Markdown,
            index: None,
            seq,
            data: full.clone(),
            last: false,
        };
        assembly.chunk(&chunk).unwrap();
    }
    let one_more = contract::Chunk {
        clip_id,
        part: contract::Part::Markdown,
        index: None,
        seq: per_limit as u32,
        data: "YQ==".into(),
        last: true,
    };
    assert_eq!(assembly.chunk(&one_more), Err(Code::TooLarge));
}
