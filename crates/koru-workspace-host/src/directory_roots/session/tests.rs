// SPDX-License-Identifier: MPL-2.0

use super::*;

const ROOT: &str = "cb93eb68-fd0f-4258-b283-4688fea2c996";
fn root() -> DirectoryRootId {
    DirectoryRootId::parse(ROOT).unwrap()
}
fn unix(bytes: impl Into<Vec<u8>>) -> FileTabRef {
    FileTabRef::new(root(), DirectoryPath::UnixBytes(bytes.into())).unwrap()
}
fn wide(units: impl Into<Vec<u16>>) -> FileTabRef {
    FileTabRef::new(root(), DirectoryPath::WindowsWide(units.into())).unwrap()
}

#[test]
fn grammar_punctuation_newlines_and_unicode_round_trip() {
    let file = unix("notes/a,b:c|d%\n🦀.txt".as_bytes());
    let token = file.to_storage();
    assert_eq!(FileTabRef::parse(&token), Some(file));
    assert!(token.starts_with(&format!("dirfile:{ROOT}|path=u8%3Anotes%2F")));
    assert!(!token.contains(','));
    assert!(!token.contains('\n'));
    assert_eq!(token.matches('|').count(), 1);
    assert_eq!(token.matches(':').count(), 1);
    assert!(
        token.contains("%2C")
            && token.contains("%3A")
            && token.contains("%7C")
            && token.contains("%25")
    );
}

#[test]
fn unix_non_unicode_names_and_literal_backslashes_are_preserved() {
    let file = unix(vec![b'a', b'/', 0xff, b'\\', b'.', b'.', b'\\', b'b']);
    assert_eq!(FileTabRef::parse(&file.to_storage()), Some(file));
}

#[test]
fn windows_unpaired_surrogates_and_mixed_separators_are_preserved() {
    let file = wide(vec![
        b'a' as u16,
        92,
        0xd800,
        b'%' as u16,
        b',' as u16,
        47,
        0xdc00,
    ]);
    let token = file.to_storage();
    assert!(token.contains("w16%3A"));
    assert_eq!(FileTabRef::parse(&token), Some(file));
}

#[test]
fn windows_encoding_is_explicit_little_endian_and_not_lossy_unicode() {
    let file = wide(vec![0x0061, 0xd800]);
    assert_eq!(
        file.to_storage(),
        format!("dirfile:{ROOT}|path=w16%3Aa%00%00%D8")
    );
    assert_eq!(FileTabRef::parse(&file.to_storage()), Some(file));
}

#[test]
fn numeric_filename_cannot_be_parsed_as_a_scroll_suffix() {
    for file in [
        unix(b"123".as_slice()),
        wide("123".encode_utf16().collect::<Vec<_>>()),
    ] {
        let token = file.to_storage();
        assert!(token.rsplit_once(':').unwrap().1.parse::<f32>().is_err());
        let entry = format!("{token}:40");
        let (which, scroll) = entry.rsplit_once(':').unwrap();
        assert_eq!(scroll, "40");
        assert_eq!(FileTabRef::parse(which), Some(file));
    }
}

#[test]
fn malformed_tokens_never_become_partial_paths() {
    for payload in [
        "",
        "u8:",
        "u8%3A",
        "u8%3Aa%",
        "u8%3Aa%0",
        "u8%3Aa%GG",
        "u8%3Aa|other=b",
        "u8%3Aa,b",
        "w16%3Aa",
        "u16%3Afoo",
        "u8%3Afoo:9",
    ] {
        assert!(
            FileTabRef::parse(&format!("dirfile:{ROOT}|path={payload}")).is_none(),
            "{payload}"
        );
    }
    assert!(FileTabRef::parse("dirfile:invalid|path=u8%3Afoo").is_none());
    assert!(FileTabRef::parse(&format!("doc:{ROOT}|path=u8%3Afoo")).is_none());
}

#[test]
fn nul_absolute_and_traversal_paths_are_rejected_by_platform_grammar() {
    for path in ["", "/a", "a/", "a//b", ".", "..", "a/../b", "a/./b", "a\0b"] {
        assert!(
            FileTabRef::new(root(), DirectoryPath::UnixBytes(path.as_bytes().to_vec())).is_none(),
            "{path:?}"
        );
    }
    for path in [
        "",
        "C:\\a",
        "C:a",
        "\\a",
        "\\\\server\\share",
        "/a",
        "a\\..\\b",
        "a/../b",
        "a\\.\\b",
        "a\\",
        "a\\\\b",
        "a\0b",
        "a:stream",
    ] {
        assert!(
            FileTabRef::new(
                root(),
                DirectoryPath::WindowsWide(path.encode_utf16().collect())
            )
            .is_none(),
            "{path:?}"
        );
    }
    for payload in [b"u8:a\0b".as_slice(), b"w16:a\0\0\0".as_slice()] {
        assert!(
            FileTabRef::parse(&format!("dirfile:{ROOT}|path={}", percent_encode(payload)))
                .is_none()
        );
    }
}

#[test]
fn percent_decode_accepts_lowercase_hex_without_double_decoding() {
    let file = FileTabRef::parse(&format!("dirfile:{ROOT}|path=u8%3a%252e%252e")).unwrap();
    assert_eq!(
        file.relative_path(),
        &DirectoryPath::UnixBytes(b"%2e%2e".to_vec())
    );
    assert_eq!(file.root(), root());
    assert_eq!(
        file.clone().into_parts(),
        (root(), file.relative_path().clone())
    );
}

#[test]
fn recents_are_bounded_deduplicated_and_keep_most_recent_order() {
    let mut recents = RecentFiles::default();
    for index in 0..12 {
        recents.record(unix(format!("{index}.txt").into_bytes()));
    }
    assert_eq!(recents.as_slice().len(), MAX_RECENT_FILES);
    let old = recents.as_slice()[3].clone();
    recents.record(old.clone());
    assert_eq!(recents.as_slice()[0], old);
    assert_eq!(recents.as_slice().len(), MAX_RECENT_FILES);
    assert_eq!(RecentFiles::parse(&recents.to_storage()), recents);
}

#[test]
fn malformed_and_duplicate_recent_tokens_do_not_drop_neighboring_files() {
    let first = unix(b"first.txt".as_slice());
    let second = unix(b"second.txt".as_slice());
    let recent = RecentFiles::parse(&format!(
        "{},bad,{},{}",
        first.to_storage(),
        first.to_storage(),
        second.to_storage()
    ));
    assert_eq!(recent.as_slice(), &[first, second]);
}

#[test]
fn copied_sessions_discard_unknown_roots_and_binding_removal_clears_references() {
    let other = DirectoryRootId::parse("91c08e1b-4893-4d5a-91dd-7d180b09a1af").unwrap();
    let known = unix(b"known.txt".as_slice());
    let foreign =
        FileTabRef::new(other, DirectoryPath::UnixBytes(b"foreign.txt".to_vec())).unwrap();
    let mut recent =
        RecentFiles::parse(&format!("{},{}", foreign.to_storage(), known.to_storage()));
    recent.retain_known_roots(|id| id == root());
    assert_eq!(recent.as_slice(), &[known]);
    recent.remove_root(root());
    assert!(recent.as_slice().is_empty());
}

fn folder(path: &str) -> koru_api_client::directory_roots::DirectoryTarget {
    koru_api_client::directory_roots::DirectoryTarget {
        root: root(),
        relative: DirectoryPath::from_path(std::path::Path::new(path)),
    }
}

fn mention(n: u128) -> uuid::Uuid {
    uuid::Uuid::from_u128(n)
}

#[test]
fn a_mentioned_folder_is_kept_by_its_pills_id_and_read_back() {
    let mut mentions = FolderMentions::default();
    assert!(mentions.record(mention(1), folder("")));
    assert!(mentions.record(mention(2), folder("Clients/Big, Corp=1|x")));
    let text = mentions.to_storage();
    // One settings line: nothing in a name can end the row or the line.
    assert_eq!(text.matches(',').count(), 1);
    assert!(!text.contains('\n'));
    // The attached folder itself is a row without a path.
    assert!(text.ends_with(&format!("{}=dirfolder:{ROOT}", mention(1))));

    let read = FolderMentions::parse(&text);
    assert_eq!(read, mentions);
    assert_eq!(read.get(mention(1)), Some(&folder("")));
    assert_eq!(
        read.id_of(&folder("Clients/Big, Corp=1|x")),
        Some(mention(2))
    );
    assert_eq!(read.get(mention(3)), None);
}

#[test]
fn a_folder_is_mentioned_under_one_id_and_an_id_names_one_folder() {
    let mut mentions = FolderMentions::default();
    assert!(mentions.record(mention(1), folder("a")));
    assert!(!mentions.record(mention(1), folder("a")), "already known");
    // The same folder under a newer id: the older row gives way.
    assert!(mentions.record(mention(2), folder("a")));
    assert_eq!(mentions.iter().count(), 1);
    assert_eq!(mentions.id_of(&folder("a")), Some(mention(2)));
    // A path that leaves the attached folder is never kept.
    assert!(!mentions.record(mention(3), folder("../outside")));
    assert_eq!(mentions.get(mention(3)), None);
}

#[test]
fn a_mention_follows_a_rename_and_goes_with_its_attached_folder() {
    let mut mentions = FolderMentions::default();
    mentions.record(mention(1), folder("old"));
    mentions.record(mention(2), folder("old/inside"));
    mentions.record(mention(3), folder("other"));
    mentions.remap(&folder("old"), &folder("new"), true);
    assert_eq!(mentions.get(mention(1)), Some(&folder("new")));
    assert_eq!(mentions.get(mention(2)), Some(&folder("new/inside")));
    assert_eq!(mentions.get(mention(3)), Some(&folder("other")));

    mentions.retain_known_roots(|known| known == root());
    assert_eq!(mentions.iter().count(), 3);
    mentions.remove_root(root());
    assert!(mentions.is_empty());
}

#[test]
fn a_damaged_mention_row_is_dropped_and_its_neighbors_are_kept() {
    let good = format!("{}=dirfolder:{ROOT}", mention(7));
    let read = FolderMentions::parse(&format!(
        "nonsense,{}=dirfile:{ROOT},{good},not-an-id=dirfolder:{ROOT},{}=dirfolder:{ROOT}|path=zz",
        mention(8),
        mention(9),
    ));
    assert_eq!(read.to_storage(), good);
    assert!(FolderMentions::parse("").is_empty());
}
