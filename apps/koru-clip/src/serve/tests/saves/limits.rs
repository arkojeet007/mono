// SPDX-License-Identifier: MPL-2.0

//! **Limits** (PLAN Increment 8, S5) through `converse` against a Store
//! served over its own routes: TECHNICAL §20 *The size of the request* and
//! *Text at the limit*, and §19 item 23, how large the snapshot of an 8 MiB
//! article is, raw and as the chosen route encodes it.

use clip::assembly::{Capture, MAX_CHUNK_PAYLOAD_BYTES, MAX_MARKDOWN_BYTES};
use clip::contract::{Begin, Commit, Dir, Kind, MissingReason};

use super::*;

/// Standard base64, as the extension sends a chunk's data. Written here so
/// the helper takes no dependency for a test.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let n = (u32::from(group[0]) << 16)
            | (u32::from(*group.get(1).unwrap_or(&0)) << 8)
            | u32::from(*group.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= group.len() {
                out.push(ALPHABET[((n >> shift) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// An article as the extension keeps it at its limit: headings, prose in more
/// than one script, code blocks with blank lines, and tables, whole sections
/// up to 8 MiB. Made here, never stored.
fn article_at_the_limit() -> String {
    let mut out = String::from("# An article at the limit\n\n");
    let mut n = 0;
    loop {
        let section = format!(
            "## Section {n}\n\n{}\n\n```rust\nfn main() {{}}\n\nlet x = {n};\n```\n\n| a | b |\n| --- | --- |\n| {n} | ü |\n\n",
            "Le café coûte 3 € — naïve façade, 東京の朝. ".repeat(12),
        );
        if out.len() + section.len() > MAX_MARKDOWN_BYTES {
            return out;
        }
        out.push_str(&section);
        n += 1;
    }
}

fn messages(clip: uuid::Uuid, workspace: WorkspaceId, markdown: &str) -> Vec<serde_json::Value> {
    let mut out = vec![serde_json::json!({
        "type": "begin", "clip_id": clip, "workspace_id": workspace.as_uuid(),
        "clicked_at": 1, "kind": "article", "url": "https://example.org/long",
        "title": "A long page", "still_loading": false, "text_cut": true,
        "picture_count": 0
    })];
    let pieces: Vec<&[u8]> = markdown
        .as_bytes()
        .chunks(MAX_CHUNK_PAYLOAD_BYTES)
        .collect();
    let count = pieces.len();
    for (seq, piece) in pieces.into_iter().enumerate() {
        out.push(serde_json::json!({
            "type": "chunk", "clip_id": clip, "part": "markdown", "seq": seq,
            "data": base64(piece),
            "last": seq + 1 == count
        }));
    }
    out.push(serde_json::json!({
        "type": "commit", "clip_id": clip, "sent": [], "left_out": [], "closed_early": false
    }));
    out
}

/// §20 *The size of the request* and *Text at the limit*: an article of
/// 8 MiB whose encoded publication is far over 2 MiB is published through
/// the import route, once, and `saved` names the cut text. §19 item 23: the
/// sizes, printed (`--nocapture`) for EXECUTION.md.
#[test]
fn an_article_at_the_limit_is_published_through_the_import_route_and_says_its_text_was_cut() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let markdown = article_at_the_limit();
    assert!(markdown.len() <= MAX_MARKDOWN_BYTES);
    assert!(markdown.len() > MAX_MARKDOWN_BYTES - 4096);

    // §19 item 23: the snapshot the helper builds, raw and as the import
    // route's JSON carries it.
    let clip_id = uuid::Uuid::new_v4();
    let capture = Capture {
        begin: Begin {
            clip_id,
            workspace_id: d.as_uuid(),
            clicked_at: 1,
            kind: Kind::Article,
            url: "https://example.org/long".into(),
            title: "A long page".into(),
            site_name: None,
            author: None,
            published: None,
            lang: "en".into(),
            dir: Dir::default(),
            still_loading: false,
            text_cut: true,
            picture_count: 0,
        },
        markdown: markdown.clone(),
        listed: Default::default(),
        commit: Commit {
            clip_id,
            sent: Vec::new(),
            left_out: Vec::new(),
            closed_early: false,
        },
    };
    let built = clip::page::build_clip(d, &capture).unwrap();
    let raw = built.page.snapshot.len();
    let encoded = serde_json::to_vec(&koru_store_wire::NewDocument {
        id: None,
        title: built.page.title.clone(),
        kind: "page".into(),
        mime: None,
        parent: None,
        index: None,
        trashed_at: None,
        snapshot: Some(built.page.snapshot.clone()),
    })
    .unwrap()
    .len();
    eprintln!(
        "an article of {} bytes of Markdown: a snapshot of {raw} bytes, {encoded} bytes as the import route's JSON",
        markdown.len()
    );
    assert!(encoded > 2 * 1024 * 1024, "the request this test is for");

    let hello = serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "clip_id": clip_id, "recheck": []
    });
    let answers = talk(&served, hello, &messages(clip_id, d, &markdown));
    let Some(FromHelper::Saved(saved)) = answers.last() else {
        panic!("{answers:?}");
    };
    assert!(!saved.replayed);
    assert!(
        saved
            .missing
            .iter()
            .any(|missing| missing.reason == MissingReason::Text),
        "text_cut reaches the saved answer"
    );
    assert_eq!(served.imports(), 1, "one request, through the import route");
    let id = DocumentId::from_uuid(clip_id);
    assert_eq!(served.children(d, Some(web_clips(d, 0))), [id]);
    assert!(holds(&served.list(d), id));
}

/// §20 *Limits while receiving*: Markdown that crosses its limit mid-stream
/// is answered `too_large` at that chunk; nothing after it is read, and
/// nothing is sent to the Store.
#[test]
fn markdown_crossing_its_limit_mid_stream_is_too_large_at_that_chunk_and_nothing_is_sent() {
    let served = Served::in_memory(1);
    let d = served.workspaces[0];
    let clip_id = uuid::Uuid::new_v4();
    let over = "a".repeat(MAX_MARKDOWN_BYTES + 1);
    let mut rest = messages(clip_id, d, &over);
    // A message after the crossing chunk that would be a protocol fault if
    // it were read: it must not be.
    let crossing = MAX_MARKDOWN_BYTES / MAX_CHUNK_PAYLOAD_BYTES + 1;
    rest.insert(crossing + 1, serde_json::json!({"type": "begin"}));
    let hello = serde_json::json!({
        "type": "hello", "protocol": 1, "extension_version": "0.1.0",
        "browser": "chrome", "clip_id": clip_id, "recheck": []
    });
    let answers = talk(&served, hello, &rest);
    assert_eq!(error_of(&answers), Some(Code::TooLarge), "{answers:?}");
    assert_eq!(answers.len(), 2, "ready, then too_large, and nothing more");
    assert_eq!(served.imports(), 0);
}
