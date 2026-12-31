// SPDX-License-Identifier: MPL-2.0

use std::time::Duration;

use koru_store_core::ids::{ProfileId, WorkspaceId};

use super::*;

fn front(since_start: Option<Duration>) -> Front {
    Front {
        profile: ProfileId::new(),
        workspace: WorkspaceId::new(),
        workspace_name: "Reading".into(),
        since_start,
    }
}

#[test]
fn a_front_written_is_read_back_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent").join("clip-target-v1.json");
    for since_start in [Some(Duration::from_millis(123_456)), None] {
        let written = front(since_start);
        write(&path, &written).unwrap();
        assert_eq!(read(&path), Some(written));
    }
    // Small, and nothing but ids, a name and a number.
    assert!(std::fs::metadata(&path).unwrap().len() < 512);
}

#[test]
fn anything_but_a_record_of_this_shape_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip-target-v1.json");
    assert_eq!(read(&path), None, "missing");
    for body in [
        "".to_owned(),
        "not json".to_owned(),
        "{}".to_owned(),
        r#"{"profile":"x","workspace":"y","workspace_name":"A"}"#.to_owned(),
        // A field this build does not know: a shape it does not read.
        format!(
            r#"{{"profile":"{}","workspace":"{}","workspace_name":"A","since_start_ms":1,"more":true}}"#,
            ProfileId::new().to_storage(),
            WorkspaceId::new().to_storage()
        ),
        format!("{{\"padding\":\"{}\"}}", "x".repeat(8 * 1024)),
    ] {
        std::fs::write(&path, body).unwrap();
        assert_eq!(read(&path), None);
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert_eq!(read(&path), None, "a folder");
}

#[test]
fn the_worker_writes_the_newest_front() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent").join("clip-target-v1.json");
    let writer = Writer::open(path.clone());
    let last = front(Some(Duration::from_secs(9)));
    for n in 0..20 {
        writer.write(front(Some(Duration::from_secs(n))));
    }
    writer.write(last.clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while read(&path).as_ref() != Some(&last) {
        assert!(std::time::Instant::now() < deadline, "never written");
        std::thread::sleep(Duration::from_millis(10));
    }
    // No temporary file is left beside it.
    let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [std::ffi::OsString::from("clip-target-v1.json")]);
}

/// TECHNICAL §19 item 24, on this computer: the clock counts through sleep
/// (asserted by hand, see EXECUTION.md), and here that it reads, moves
/// forward and is at least as long as this process has been running.
#[test]
fn the_since_start_clock_reads_and_moves_forward() {
    let first = since_start().expect("a since-start clock on this platform");
    std::thread::sleep(Duration::from_millis(20));
    let second = since_start().unwrap();
    assert!(
        second >= first + Duration::from_millis(20),
        "{first:?} {second:?}"
    );
    assert!(first > Duration::from_secs(1));
}
