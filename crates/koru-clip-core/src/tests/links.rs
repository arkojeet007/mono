// SPDX-License-Identifier: MPL-2.0

//! A picture past the picture list's 200, written into the Markdown as a link
//! (contract §3), as the reader builds it: the cases of
//! `contracts/vectors/web-clip-v1/picture-links.json`, whose `written` the
//! extension's tests produce. The page controls the text and the address, so
//! each case must build into exactly the links and the text it names.

use std::collections::BTreeMap;

use koru_core::WorkspaceId;
use koru_core::node::AttrValue;
use koru_core::schema::WorkspaceDoc;
use serde_json::Value;

const LINKS: &str = include_str!("../../../../contracts/vectors/web-clip-v1/picture-links.json");

/// Every link address in a built page, and each row's text with its labels.
fn read(markdown: &str) -> (Vec<String>, Vec<String>) {
    let built = koru_import_markdown::build_web_document(
        WorkspaceId::new(),
        "Links",
        markdown,
        &BTreeMap::new(),
    )
    .unwrap();
    let doc = WorkspaceDoc::from_snapshot(&built.snapshot).unwrap();
    let mut links = Vec::new();
    let mut texts = Vec::new();
    for (id, _) in doc.walk().unwrap() {
        let node = doc.read(id).unwrap();
        let mut text = node.content.as_text().unwrap_or_default().to_owned();
        for attr in node.content.attrs() {
            if let AttrValue::Url(url) = &attr.value {
                links.push(url.clone());
            }
            if let Some(label) = &attr.label {
                text.push_str(&format!(" [{label}]"));
            }
        }
        texts.push(text);
    }
    (links, texts)
}

/// What the reader builds from each case's written Markdown: only the links
/// and the text the vector names, so no page-made text or address becomes
/// markup, another link, or a link anywhere but its own checked address.
#[test]
fn each_written_picture_builds_into_only_its_own_link_and_text() {
    let file: Value = serde_json::from_str(LINKS).unwrap();
    let cases = file["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 22);
    for case in cases {
        let name = case["case"].as_str().unwrap();
        let (links, texts) = read(case["written"].as_str().unwrap());
        let strings = |key: &str| -> Vec<String> {
            case[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|value| value.as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(links, strings("reader_links"), "{name}: the links");
        assert_eq!(texts, strings("reader_text"), "{name}: the text");
        for link in &links {
            assert!(
                link.starts_with("https://pictures.example/"),
                "{name}: only the case's own address is linked: {link}"
            );
        }
        let linkable = case["linkable"].as_bool().unwrap();
        if linkable && !case["picture"]["in_link"].as_bool().unwrap() {
            assert!(
                !links.is_empty() || name == "W19" || name == "W21",
                "{name}"
            );
        }
        if !linkable {
            assert!(
                links.is_empty(),
                "{name}: no link for an address the reader refuses"
            );
        }
    }
}

/// A page whose pictures past the 200 were written as links: the helper
/// accepts it with the listed 200, counts every picture missing, and the page
/// holds a link for each listed picture and each written one (limits.json
/// P3; P4 at the text limit is in `limits.rs`).
#[test]
fn the_helper_builds_the_written_links_and_counts_every_picture() {
    let images: Vec<String> = (0..230)
        .map(|index| format!("https://pictures.example/{index}.png"))
        .collect();
    let mut markdown = String::from("# Pictures\n\n");
    for (index, url) in images.iter().enumerate() {
        if index < 200 {
            markdown.push_str(&format!("![p](koru-clip:{index})\n\n"));
        } else {
            markdown.push_str(&format!("[p](<{url}>)\n\n"));
        }
    }
    let listed: Vec<(u32, &str)> = (0..200).map(|i| (i as u32, images[i].as_str())).collect();
    let capture = super::capture(&markdown, &listed, 230);
    let clip = crate::page::build_clip(WorkspaceId::new(), &capture).unwrap();
    assert_eq!((clip.pictures_total, clip.pictures_missing), (230, 230));
    let doc = WorkspaceDoc::from_snapshot(&clip.page.snapshot).unwrap();
    let mut links = Vec::new();
    for (id, _) in doc.walk().unwrap() {
        for attr in doc.read(id).unwrap().content.attrs() {
            if let AttrValue::Url(url) = &attr.value {
                links.push(url.clone());
            }
        }
    }
    assert_eq!(links, images);
}
