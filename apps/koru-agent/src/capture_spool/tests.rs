// SPDX-License-Identifier: MPL-2.0

use super::*;

fn a_task(title: &str) -> Record {
    Record::new(
        ProfileId::new(),
        WorkspaceId::new(),
        Captured::Task(TaskCapture {
            document_id: None,
            node_id: Uuid::new_v4(),
            title: title.into(),
            due: Some(Due::Date {
                date: "2026-12-18".into(),
            }),
            list_id: None,
        }),
    )
}

fn files(root: &Path) -> usize {
    std::fs::read_dir(root.join("local/pending-captures")).map_or(0, |found| found.count())
}

#[test]
fn what_was_written_is_read_back_oldest_first() {
    let root = tempfile::tempdir().unwrap();
    let spool = Spool::beside(&root.path().join("store"));
    assert!(spool.open().is_empty());
    let (mut first, mut second) = (a_task("first"), a_task("second"));
    (first.created_at_ms, second.created_at_ms) = (1, 2);
    spool.write(&second).unwrap();
    spool.write(&first).unwrap();
    assert!(spool.open() == [first.clone(), second.clone()]);
    spool.remove(first.id);
    assert!(spool.open() == [second]);
}

/// The file is the format: another build has to read it.
#[test]
fn the_file_is_the_one_that_was_agreed() {
    let root = tempfile::tempdir().unwrap();
    let spool = Spool::beside(&root.path().join("store"));
    let record = a_task("Buy oat milk");
    spool.write(&record).unwrap();
    let path = root
        .path()
        .join(format!("local/pending-captures/{}.json", record.id));
    let file: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(file["schema_version"], 1);
    assert_eq!(file["kind"], "task");
    assert_eq!(file["title"], "Buy oat milk");
    assert_eq!(file["due"]["date"], "2026-12-18");
    assert_eq!(file["workspace_id"], record.workspace_id.to_storage());
    assert!(file.get("list_id").is_none());
}

/// **The disk says no**: the caller hears it and nothing half-written is left.
#[test]
fn a_write_that_fails_leaves_nothing_behind() {
    let root = tempfile::tempdir().unwrap();
    // A file where the folder belongs.
    std::fs::write(root.path().join("local"), b"in the way").unwrap();
    let spool = Spool::beside(&root.path().join("store"));
    assert!(spool.write(&a_task("kept by the Launcher")).is_err());
    assert_eq!(files(root.path()), 0);

    let root = tempfile::tempdir().unwrap();
    let spool = Spool::beside(&root.path().join("store"));
    let long = a_task(&"x".repeat(MAX_BYTES));
    assert!(
        spool.write(&long).is_err(),
        "more than one capture may hold"
    );
    assert_eq!(files(root.path()), 0);
}

#[test]
fn leftovers_are_swept_and_what_cannot_be_read_is_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let spool = Spool::beside(&root.path().join("store"));
    let record = a_task("good");
    spool.write(&record).unwrap();
    let folder = root.path().join("local/pending-captures");
    let (orphan, kept) = (Uuid::new_v4(), record.id);
    for name in [
        format!("{orphan}.tmp"),
        format!("{orphan}.png"),
        format!("{kept}.png"),
        "broken.json".into(),
    ] {
        std::fs::write(folder.join(name), b"{").unwrap();
    }
    let mut newer = a_task("from a newer Koru");
    newer.schema_version = 2;
    spool.write(&newer).unwrap();

    assert!(spool.open() == [record]);
    assert!(!folder.join(format!("{orphan}.tmp")).exists());
    assert!(!folder.join(format!("{orphan}.png")).exists());
    assert!(folder.join(format!("{kept}.png")).exists());
    assert!(folder.join("broken.json").exists());
    assert!(folder.join(format!("{}.json", newer.id)).exists());
}

#[test]
fn printing_a_record_shows_none_of_its_words() {
    let shown = format!("{:?}", a_task("a private errand"));
    assert!(shown.starts_with("Record(task "));
    assert!(!shown.contains("errand"));
}

#[test]
fn a_due_survives_the_disk() {
    let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
    for when in [
        koru_when::When::Date(day),
        koru_when::When::Wall(day.and_hms_opt(15, 30, 0).unwrap()),
    ] {
        let due = Due::of(when).expect("a phrase is a day or a moment");
        let there: Due = serde_json::from_str(&serde_json::to_string(&due).unwrap()).unwrap();
        assert_eq!(
            there.temporal(),
            Some(koru_time_zone::to_temporal(when.into()))
        );
    }
}
