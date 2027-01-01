// SPDX-License-Identifier: MPL-2.0

//! The limits as the helper counts them (TECHNICAL §6; contract §3), on the
//! pages of `contracts/vectors/web-clip-v1/limits.json`. The extension's tests
//! (`apps/browser-extension/test/limits.test.mjs`) make the same bytes from the
//! same recipes and cut, store and send them; here the helper must accept
//! exactly what the extension keeps, at the same count, and answer the whole
//! page as the vector says. Nothing large is stored: every page is made here.

use base64::Engine;
use serde_json::Value;
use uuid::Uuid;

use crate::assembly::{Assembly, MAX_CHUNK_PAYLOAD_BYTES, MAX_PICTURE_LIST_BYTES};
use crate::contract::{Begin, Chunk, Code, Commit, Dir, Kind, ListedPicture, Part};

const LIMITS: &str = include_str!("../../../../contracts/vectors/web-clip-v1/limits.json");

fn vectors() -> Value {
    serde_json::from_str(LIMITS).expect("limits.json is JSON")
}

/// FNV-1a, 64 bits, as 16 hex digits: the vector's check that both sides
/// made the same bytes.
fn fnv1a64(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn page(segments: &Value) -> Vec<u8> {
    let mut out = String::new();
    for segment in segments.as_array().unwrap() {
        let text = segment["text"].as_str().unwrap();
        out.push_str(&text.repeat(segment["times"].as_u64().unwrap() as usize));
    }
    out.into_bytes()
}

fn address(index: u32, recipe: &Value) -> String {
    let bytes = recipe["bytes"].as_u64().unwrap() as usize;
    let data_every = recipe["data_every"].as_u64().unwrap() as u32;
    if data_every > 0 && index % data_every == data_every - 1 {
        format!("data:image/png;base64,{}", "A".repeat(bytes - 22))
    } else {
        format!(
            "https://pictures.example/{index:06}/{}",
            "a".repeat(bytes - 32)
        )
    }
}

fn begin(picture_count: u32) -> Begin {
    Begin {
        clip_id: Uuid::nil(),
        workspace_id: Uuid::nil(),
        clicked_at: 0,
        kind: Kind::Article,
        url: "https://example.org/limits".into(),
        title: "Limits".into(),
        site_name: None,
        author: None,
        published: None,
        lang: "en".into(),
        dir: Dir::default(),
        still_loading: false,
        text_cut: false,
        picture_count,
    }
}

/// One part, sent as the extension chunks it, into `assembly`: the first
/// refusal, or how many chunks it took.
fn send(assembly: &mut Assembly, part: Part, bytes: &[u8]) -> Result<usize, Code> {
    let pieces: Vec<&[u8]> = if bytes.is_empty() {
        vec![&[]]
    } else {
        bytes.chunks(MAX_CHUNK_PAYLOAD_BYTES).collect()
    };
    let count = pieces.len();
    for (seq, piece) in pieces.into_iter().enumerate() {
        assembly.chunk(&Chunk {
            clip_id: Uuid::nil(),
            part,
            index: None,
            seq: seq as u32,
            data: base64::engine::general_purpose::STANDARD.encode(piece),
            last: seq + 1 == count,
        })?;
    }
    Ok(count)
}

fn commit() -> Commit {
    Commit {
        clip_id: Uuid::nil(),
        sent: Vec::new(),
        left_out: Vec::new(),
        closed_early: false,
    }
}

#[test]
fn the_helper_accepts_what_the_extension_keeps_and_answers_the_whole_page_as_the_vector_says() {
    let file = vectors();
    for vector in file["markdown"].as_array().unwrap() {
        let name = vector["case"].as_str().unwrap();
        let expect = &vector["expect"];
        let whole = page(&vector["segments"]);
        assert_eq!(
            whole.len() as u64,
            expect["bytes"].as_u64().unwrap(),
            "{name}"
        );
        assert_eq!(
            fnv1a64(&whole),
            expect["fnv1a64"].as_str().unwrap(),
            "{name}"
        );

        // What the extension keeps is the page up to its cut.
        let kept_bytes = expect["kept_bytes"].as_u64().unwrap() as usize;
        let kept = &whole[..kept_bytes];
        assert_eq!(
            fnv1a64(kept),
            expect["kept_fnv1a64"].as_str().unwrap(),
            "{name}"
        );
        let mut assembly = Assembly::new(begin(0));
        send(&mut assembly, Part::Markdown, kept).unwrap_or_else(|code| panic!("{name}: {code:?}"));
        let capture = assembly.finish(commit()).unwrap();
        assert_eq!(
            capture.markdown.len(),
            kept_bytes,
            "{name}: counted the same"
        );

        // The whole page, uncut, as a faulty sender would send it.
        let mut assembly = Assembly::new(begin(0));
        let answer = match send(&mut assembly, Part::Markdown, &whole) {
            Ok(_) => "accepted",
            Err(Code::TooLarge) => "too_large",
            Err(code) => panic!("{name}: {code:?}"),
        };
        assert_eq!(answer, expect["helper_whole"].as_str().unwrap(), "{name}");
    }
}

#[test]
fn the_helper_reads_every_entry_the_extension_lists() {
    let file = vectors();
    for vector in file["picture_lists"].as_array().unwrap() {
        let name = vector["case"].as_str().unwrap();
        let expect = &vector["expect"];
        let count = vector["count"].as_u64().unwrap() as u32;
        // The extension lists the first 200 pictures with an `https` address
        // it can carry; the vector says which, and how many bytes they make.
        let listed: Vec<ListedPicture> = (0..count)
            .map(|index| ListedPicture {
                index,
                url: address(index, &vector["address"]),
                loaded: false,
            })
            .filter(|entry| entry.url.starts_with("https:"))
            .take(200)
            .collect();
        assert_eq!(
            listed.len() as u64,
            expect["listed"].as_u64().unwrap(),
            "{name}"
        );
        assert_eq!(
            u64::from(listed.last().unwrap().index),
            expect["last_listed"].as_u64().unwrap(),
            "{name}"
        );
        let body = serde_json::to_vec(&listed).unwrap();
        assert_eq!(
            body.len() as u64,
            expect["list_bytes"].as_u64().unwrap(),
            "{name}"
        );

        let mut assembly = Assembly::new(begin(count));
        let chunks = send(&mut assembly, Part::PictureList, &body).unwrap();
        assert_eq!(
            chunks as u64,
            expect["list_chunks"].as_u64().unwrap(),
            "{name}"
        );
        let capture = assembly.finish(commit()).unwrap();
        assert_eq!(
            capture.listed.len() as u64,
            expect["helper_listed"].as_u64().unwrap(),
            "{name}: every entry listed is read, whatever its index"
        );
    }
}

#[test]
fn a_list_over_two_mib_is_too_large_at_the_chunk_that_crosses() {
    let entries: Vec<ListedPicture> = (0..260)
        .map(|index| ListedPicture {
            index,
            url: format!(
                "https://pictures.example/{index:06}/{}",
                "a".repeat(8192 - 32)
            ),
            loaded: false,
        })
        .collect();
    let body = serde_json::to_vec(&entries).unwrap();
    assert!(body.len() > MAX_PICTURE_LIST_BYTES);
    let crossing = MAX_PICTURE_LIST_BYTES / MAX_CHUNK_PAYLOAD_BYTES;
    let mut assembly = Assembly::new(begin(260));
    for (seq, piece) in body.chunks(MAX_CHUNK_PAYLOAD_BYTES).enumerate() {
        let answer = assembly.chunk(&Chunk {
            clip_id: Uuid::nil(),
            part: Part::PictureList,
            index: None,
            seq: seq as u32,
            data: base64::engine::general_purpose::STANDARD.encode(piece),
            last: false,
        });
        if seq < crossing {
            assert_eq!(answer, Ok(()), "chunk {seq}");
        } else {
            assert_eq!(answer, Err(Code::TooLarge), "chunk {seq}");
            return;
        }
    }
    panic!("the list never crossed its limit");
}

#[test]
fn past_two_hundred_entries_the_list_is_not_read() {
    let entries: Vec<ListedPicture> = (0..230)
        .map(|index| ListedPicture {
            index,
            url: format!("https://pictures.example/{index}"),
            loaded: false,
        })
        .collect();
    let mut assembly = Assembly::new(begin(230));
    send(
        &mut assembly,
        Part::PictureList,
        &serde_json::to_vec(&entries).unwrap(),
    )
    .unwrap();
    let capture = assembly.finish(commit()).unwrap();
    assert_eq!(capture.listed.len(), 200);
    assert_eq!(capture.listed.keys().last(), Some(&199));
}

/// A picture-links case's page as the extension writes it: each listed
/// picture as `koru-clip:<index>`, each picture past the 200 with a web
/// address as `[alt](<address>)`, the rest as they were (contract §3).
fn written_page(vector: &Value, listed: &[ListedPicture]) -> String {
    let count = vector["count"].as_u64().unwrap() as u32;
    let alt = vector["alt"].as_str().unwrap();
    let last_listed = listed.last().map_or(0, |entry| entry.index);
    let blocks: Vec<String> = (0..count)
        .map(|index| {
            let url = address(index, &vector["address"]);
            if index > last_listed && url.starts_with("https:") {
                format!("[{alt}](<{url}>)")
            } else {
                format!("![{alt}](koru-clip:{index})")
            }
        })
        .collect();
    format!("# Pictures\n\n{}\n", blocks.join("\n\n"))
}

/// Pictures past the 200 written as links (limits.json P3, P4): the helper
/// gets the same bytes the extension wrote, accepts what it keeps, answers
/// the whole page as the vector says, and builds a page that counts every
/// picture kept as missing and holds a link for each listed and each written.
#[test]
fn the_helper_takes_pictures_past_the_200_written_as_links() {
    let file = vectors();
    for vector in file["picture_links"].as_array().unwrap() {
        let name = vector["case"].as_str().unwrap();
        let expect = &vector["expect"];
        let count = vector["count"].as_u64().unwrap() as u32;
        let listed: Vec<ListedPicture> = (0..count)
            .map(|index| ListedPicture {
                index,
                url: address(index, &vector["address"]),
                loaded: false,
            })
            .filter(|entry| entry.url.starts_with("https:"))
            .take(200)
            .collect();
        assert_eq!(
            listed.len() as u64,
            expect["listed"].as_u64().unwrap(),
            "{name}"
        );

        let whole = written_page(vector, &listed).into_bytes();
        assert_eq!(
            whole.len() as u64,
            expect["written_bytes"].as_u64().unwrap(),
            "{name}"
        );
        assert_eq!(
            fnv1a64(&whole),
            expect["written_fnv1a64"].as_str().unwrap(),
            "{name}"
        );
        let kept = &whole[..expect["kept_bytes"].as_u64().unwrap() as usize];
        assert_eq!(
            fnv1a64(kept),
            expect["kept_fnv1a64"].as_str().unwrap(),
            "{name}"
        );

        // The whole written page, sent uncut.
        let mut assembly = Assembly::new(begin(count));
        let answer = send(&mut assembly, Part::Markdown, &whole).err();
        let verdict = match answer {
            None => "accepted",
            Some(Code::TooLarge) => "too_large",
            Some(other) => panic!("{name}: {other:?}"),
        };
        assert_eq!(verdict, expect["helper_whole"].as_str().unwrap(), "{name}");

        // What the extension keeps and sends, with its `picture_count`.
        let picture_count = expect["picture_count"].as_u64().unwrap() as u32;
        let mut assembly = Assembly::new(begin(picture_count));
        send(&mut assembly, Part::Markdown, kept).unwrap();
        send(
            &mut assembly,
            Part::PictureList,
            &serde_json::to_vec(&listed).unwrap(),
        )
        .unwrap();
        let capture = assembly.finish(commit()).unwrap();
        let clip = crate::page::build_clip(koru_core::WorkspaceId::new(), &capture).unwrap();
        let total = expect["helper_pictures_total"].as_u64().unwrap() as u32;
        assert_eq!(
            (clip.pictures_total, clip.pictures_missing),
            (total, total),
            "{name}"
        );
        let doc = koru_core::schema::WorkspaceDoc::from_snapshot(&clip.page.snapshot).unwrap();
        let mut links = 0u64;
        for (id, _) in doc.walk().unwrap() {
            for attr in doc.read(id).unwrap().content.attrs() {
                if let koru_core::node::AttrValue::Url(url) = &attr.value {
                    assert!(
                        url.starts_with("https://pictures.example/"),
                        "{name}: {url}"
                    );
                    links += 1;
                }
            }
        }
        assert_eq!(links, expect["helper_links"].as_u64().unwrap(), "{name}");
    }
}
