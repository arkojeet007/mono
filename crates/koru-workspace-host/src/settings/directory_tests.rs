// SPDX-License-Identifier: MPL-2.0
use super::*;

fn file(path: DirectoryPath) -> TabRef {
    TabRef::DirectoryFile {
        root: DirectoryRootId::new(),
        relative_path: path,
    }
}

#[test]
fn directory_tokens_round_trip_every_session_grammar_delimiter() {
    for path in [
        DirectoryPath::UnixBytes(b"a,b|c@d:%e\n42".to_vec()),
        DirectoryPath::WindowsWide(vec![97, 47, 0xd800, 37, 10, 50]),
    ] {
        let tab = file(path);
        let text = write_tabs(&[
            (TabRef::Welcome, 0.0),
            (tab.clone(), 42.0),
            (TabRef::Manage, 1.0),
        ]);
        assert_eq!(
            parse_tabs(&text),
            vec![(TabRef::Welcome, 0.0), (tab, 42.0), (TabRef::Manage, 1.0)]
        );
        assert_eq!(text.lines().count(), 1);
    }
}

#[test]
fn directory_tabs_pins_panes_and_independent_recents_share_existing_session_file() {
    let tab = file(DirectoryPath::UnixBytes(b"folder/a,b:99".to_vec()));
    let TabRef::DirectoryFile {
        root,
        relative_path,
    } = &tab
    else {
        unreachable!()
    };
    let recent = FileTabRef::new(*root, relative_path.clone()).unwrap();
    let mut settings = Settings::default();
    settings.tabs = vec![(TabRef::Welcome, 0.0), (tab.clone(), 12.0)];
    settings.tab = 1;
    settings.recents = vec![DocumentId::new()];
    settings.directory_recents.record(recent.clone());
    settings.pane_tree = Some(PaneTreeState {
        root: PaneNodeState::Split {
            axis: SplitAxisState::Horizontal,
            ratio: 0.5,
            left: Box::new(PaneNodeState::Group {
                main: vec![(TabRef::Welcome, 0.0)],
                pinned: vec![],
                active: GroupActiveState::Main(0),
            }),
            right: Box::new(PaneNodeState::Group {
                main: vec![(tab.clone(), 12.0)],
                pinned: vec![],
                active: GroupActiveState::Main(0),
            }),
        },
        focused: vec![1],
    });
    let body = settings.profile_body();
    let restored = Settings::from_text(&body);
    assert_eq!(restored.tabs, settings.tabs);
    assert_eq!(restored.recents, settings.recents);
    assert_eq!(restored.directory_recents.as_slice(), &[recent]);
    assert_eq!(restored.tab, 1);
    assert_eq!(restored.pane_tree, settings.pane_tree);
    assert_eq!(tab.document_id(), None);
    let pin = PinnedTabRef {
        target: tab.clone(),
        workspace: WorkspaceId::new(),
        scroll: 23.0,
        show_title: true,
    };
    assert_eq!(PinnedTabRef::parse(&pin.to_storage()), Some(pin));
}

#[test]
fn malformed_directory_entry_drops_only_itself() {
    let root = DirectoryRootId::new();
    let tabs = parse_tabs(&format!(
        "welcome:2,dirfile:{root}|path=u8%3A..%2Fa:0,manage:4"
    ));
    assert_eq!(tabs, vec![(TabRef::Welcome, 2.0), (TabRef::Manage, 4.0)]);
}

#[test]
fn frozen_older_reader_drops_directory_token_and_keeps_recognized_neighbors() {
    // The pre-directory grammar's keyword/document/node branches, frozen for
    // these fixtures. An unknown prefix reaches NodeId::parse and is dropped.
    fn older(token: &str) -> Option<TabRef> {
        match token {
            "welcome" => Some(TabRef::Welcome),
            "manage" => Some(TabRef::Manage),
            other => NodeId::parse(other).map(TabRef::Node),
        }
    }
    let tab = file(DirectoryPath::UnixBytes(b"42".to_vec()));
    let line = write_tabs(&[(TabRef::Welcome, 0.0), (tab, 3.0), (TabRef::Manage, 4.0)]);
    let surviving: Vec<_> = line
        .split(',')
        .filter_map(|item| {
            let token = item
                .rsplit_once(':')
                .filter(|(_, value)| value.parse::<f32>().is_ok())
                .map_or(item, |(token, _)| token);
            older(token)
        })
        .collect();
    assert_eq!(surviving, vec![TabRef::Welcome, TabRef::Manage]);
}

#[test]
fn the_librarys_views_and_last_opened_are_lines_only_once_they_hold_something() {
    use crate::library_view::{LibraryChoice, LibraryLayout, LibraryPlace, LibrarySort};

    let mut settings = Settings::default();
    let body = settings.profile_body();
    assert!(!body.contains("library_views") && !body.contains("library_opened"));

    let on_disk = koru_api_client::directory_roots::DirectoryTarget {
        root: DirectoryRootId::new(),
        relative: DirectoryPath::from_path(std::path::Path::new("Clients/Q3")),
    };
    let folder = LibraryPlace::Folder(DocumentId::new());
    let list = LibraryChoice {
        layout: LibraryLayout::List,
        sort: LibrarySort::Name,
    };
    settings.library_views.set(folder.clone(), list);
    settings
        .library_views
        .set(LibraryPlace::Disk(on_disk.clone()), list);
    let page = DocumentId::new();
    settings.library_opened.record(page, 1_700_000_000_000);

    let body = settings.profile_body();
    assert_eq!(body.matches("library_views=").count(), 1);
    assert_eq!(body.matches("library_opened=").count(), 1);
    // ...and both come back whole.
    let mut read = Settings::from_text(&body);
    assert_eq!(read.library_views, settings.library_views);
    assert_eq!(read.library_opened.get(page), Some(1_700_000_000_000));

    // Removing the attached folder takes its folders' views with it, and
    // leaves a Koru folder's alone.
    read.forget_directory_root(on_disk.root);
    assert_eq!(
        read.library_views.get(&LibraryPlace::Disk(on_disk)).layout,
        LibraryLayout::Grid
    );
    assert_eq!(read.library_views.get(&folder), list);
}

#[test]
fn mentioned_folders_are_a_line_of_the_session_file_only_once_there_is_one() {
    let mut settings = Settings::default();
    assert!(!settings.profile_body().contains("directory_mentions"));

    let id = uuid::Uuid::from_u128(5);
    let folder = koru_api_client::directory_roots::DirectoryTarget {
        root: DirectoryRootId::new(),
        relative: DirectoryPath::from_path(std::path::Path::new("Clients/Q3")),
    };
    settings.directory_mentions.record(id, folder.clone());
    let body = settings.profile_body();
    assert_eq!(body.matches("directory_mentions=").count(), 1);
    // ...and it comes back whole.
    let read = Settings::from_text(&body);
    assert_eq!(read.directory_mentions.get(id), Some(&folder));

    // Removing the attached folder takes its mentions with it.
    let mut read = read;
    read.forget_directory_root(folder.root);
    assert!(read.directory_mentions.is_empty());
}
