// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_store_core::directory_roots::DirectoryPath;

fn disk(root: DirectoryRootId, path: &str) -> LibraryPlace {
    LibraryPlace::Disk(DirectoryTarget {
        root,
        relative: DirectoryPath::from_path(std::path::Path::new(path)),
    })
}

fn list_by(sort: LibrarySort) -> LibraryChoice {
    LibraryChoice {
        layout: LibraryLayout::List,
        sort,
    }
}

#[test]
fn each_kind_of_folder_keeps_its_own_view_and_reads_back() {
    let root = DirectoryRootId::new();
    let home = LibraryPlace::Home(WorkspaceId::new());
    let folder = LibraryPlace::Folder(DocumentId::new());
    let attached = disk(root, "");
    let inside = disk(root, "Clients/Q3, final = draft");

    let mut views = LibraryViews::default();
    assert!(views.set(home.clone(), list_by(LibrarySort::Name)));
    assert!(views.set(folder.clone(), list_by(LibrarySort::Modified)));
    assert!(views.set(attached.clone(), list_by(LibrarySort::Size)));
    assert!(views.set(
        inside.clone(),
        LibraryChoice {
            layout: LibraryLayout::Grid,
            sort: LibrarySort::Modified,
        }
    ));

    let line = views.to_storage();
    // One row per folder, and a name's own punctuation never splits a row.
    assert_eq!(line.split(',').count(), 4);
    let read = LibraryViews::parse(&line);
    assert_eq!(read, views);
    assert_eq!(read.get(&home), list_by(LibrarySort::Name));
    assert_eq!(read.get(&folder), list_by(LibrarySort::Modified));
    assert_eq!(read.get(&attached), list_by(LibrarySort::Size));
    assert_eq!(read.get(&inside).sort, LibrarySort::Modified);
}

#[test]
fn a_folder_nobody_chose_for_opens_as_its_default_and_holds_no_row() {
    let home = LibraryPlace::Home(WorkspaceId::new());
    let folder = LibraryPlace::Folder(DocumentId::new());
    let on_disk = disk(DirectoryRootId::new(), "notes");
    let mut views = LibraryViews::default();

    assert_eq!(views.get(&home).sort, LibrarySort::Opened);
    assert_eq!(views.get(&folder).sort, LibrarySort::Manual);
    assert_eq!(views.get(&on_disk).sort, LibrarySort::Name);
    assert_eq!(views.get(&home).layout, LibraryLayout::Grid);

    // Choosing the default again is no choice, and going back to it forgets
    // the row.
    assert!(!views.set(folder.clone(), folder.default_choice()));
    assert!(views.set(folder.clone(), list_by(LibrarySort::Name)));
    assert!(views.set(folder.clone(), folder.default_choice()));
    assert!(views.is_empty());
    assert_eq!(views.to_storage(), "");
}

#[test]
fn a_sort_the_folder_does_not_offer_reads_as_its_default() {
    // A folder on disk has no manual order and no last-opened time; a Koru
    // folder has no sizes.
    let on_disk = disk(DirectoryRootId::new(), "notes");
    let line = format!("list.opened={}", on_disk.token());
    let read = LibraryViews::parse(&line);
    assert_eq!(read.get(&on_disk).layout, LibraryLayout::List);
    assert_eq!(read.get(&on_disk).sort, LibrarySort::Name);

    let folder = LibraryPlace::Folder(DocumentId::new());
    let read = LibraryViews::parse(&format!("grid.size={}", folder.token()));
    assert_eq!(read.get(&folder).sort, LibrarySort::Manual);
}

#[test]
fn damaged_rows_are_dropped_and_the_rest_is_kept() {
    let folder = LibraryPlace::Folder(DocumentId::new());
    let line = format!(
        "nonsense,list.name=folder:not-an-id,tiles.name={0},list.name={0},list=,=",
        folder.token()
    );
    let read = LibraryViews::parse(&line);
    assert_eq!(read.to_storage().split(',').count(), 1);
    assert_eq!(read.get(&folder), list_by(LibrarySort::Name));
}

#[test]
fn a_folder_on_disk_keeps_its_view_through_a_rename_and_loses_it_with_its_root() {
    let root = DirectoryRootId::new();
    let other = DirectoryRootId::new();
    let target = |path: &str| DirectoryTarget {
        root,
        relative: DirectoryPath::from_path(std::path::Path::new(path)),
    };
    let mut views = LibraryViews::default();
    views.set(disk(root, "Clients/Q3"), list_by(LibrarySort::Size));
    views.set(disk(other, "Elsewhere"), list_by(LibrarySort::Name));

    views.remap(&target("Clients"), &target("Customers"), true);
    assert_eq!(
        views.get(&disk(root, "Customers/Q3")),
        list_by(LibrarySort::Size)
    );
    assert_eq!(
        views.get(&disk(root, "Clients/Q3")).layout,
        LibraryLayout::Grid
    );

    views.remove_root(root);
    assert_eq!(
        views.get(&disk(root, "Customers/Q3")).layout,
        LibraryLayout::Grid
    );
    assert_eq!(
        views.get(&disk(other, "Elsewhere")),
        list_by(LibrarySort::Name)
    );

    views.retain_known_roots(|_| false);
    assert!(views.is_empty());
}

#[test]
fn the_views_table_is_bounded_and_the_oldest_choice_gives_way() {
    let mut views = LibraryViews::default();
    let first = LibraryPlace::Folder(DocumentId::new());
    views.set(first.clone(), list_by(LibrarySort::Name));
    for _ in 0..MAX_LIBRARY_VIEWS {
        views.set(
            LibraryPlace::Folder(DocumentId::new()),
            list_by(LibrarySort::Name),
        );
    }
    assert_eq!(views.to_storage().split(',').count(), MAX_LIBRARY_VIEWS);
    assert_eq!(views.get(&first), first.default_choice());
}

#[test]
fn last_opened_is_newest_first_one_row_an_item_and_reads_back() {
    let (a, b) = (DocumentId::new(), DocumentId::new());
    let mut opened = LastOpened::default();
    assert!(opened.is_empty());
    opened.record(a, 1_000);
    opened.record(b, 2_000);
    opened.record(a, 3_000);

    assert_eq!(opened.get(a), Some(3_000));
    assert_eq!(opened.get(b), Some(2_000));
    assert_eq!(
        opened.iter().collect::<Vec<_>>(),
        vec![(a, 3_000), (b, 2_000)]
    );

    let line = opened.to_storage();
    assert_eq!(LastOpened::parse(&line), opened);
    // A damaged row costs that row only.
    let read = LastOpened::parse(&format!(
        "junk,{line},{}=soon",
        DocumentId::new().to_storage()
    ));
    assert_eq!(read, opened);
}

#[test]
fn last_opened_is_bounded() {
    let first = DocumentId::new();
    let mut opened = LastOpened::default();
    opened.record(first, 1);
    for at in 0..MAX_LIBRARY_OPENED {
        opened.record(DocumentId::new(), 2 + at as i64);
    }
    assert_eq!(opened.iter().count(), MAX_LIBRARY_OPENED);
    assert_eq!(opened.get(first), None);
}
