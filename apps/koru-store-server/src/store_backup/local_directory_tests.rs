// SPDX-License-Identifier: MPL-2.0

//! Only in-memory SQLite connections: no worker, catalog backend, or files.

use super::strip_directory_bindings;
use rusqlite::Connection;

#[test]
fn directory_backup_scrub_removes_every_version_without_parsing_or_touching_other_state() {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch(
            "CREATE TABLE store_state (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TABLE workspaces (id TEXT PRIMARY KEY, name TEXT NOT NULL);
        INSERT INTO workspaces VALUES ('native-workspace', 'Retained native content');",
        )
        .unwrap();
    let rows = [
        (
            "directory_roots.registry.v1",
            "malformed JSON with a local path",
        ),
        (
            "directory_roots.registry.v99",
            "unknown future version with another path",
        ),
        ("directory_roots.registry.", "reserved family prefix"),
        ("peer_id", "retained peer identity"),
        ("welcome.done.local", "retained welcome state"),
        ("directoryXroots.registry.v1", "not the literal prefix"),
        (
            "other.directory_roots.registry.v1",
            "not the leading prefix",
        ),
    ];
    for (key, value) in rows {
        connection
            .execute("INSERT INTO store_state VALUES (?1, ?2)", [key, value])
            .unwrap();
    }
    strip_directory_bindings(&connection).unwrap();
    strip_directory_bindings(&connection).unwrap();
    let kept: Vec<(String, String)> = connection
        .prepare("SELECT key, value FROM store_state ORDER BY key")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut expected: Vec<_> = rows[3..]
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    expected.sort();
    assert_eq!(kept, expected);
    let name: String = connection
        .query_row("SELECT name FROM workspaces", [], |row| row.get(0))
        .unwrap();
    assert_eq!(name, "Retained native content");
    let secure_delete: i32 = connection
        .pragma_query_value(None, "secure_delete", |row| row.get(0))
        .unwrap();
    assert_eq!(secure_delete, 1);
    let free_pages: i64 = connection
        .pragma_query_value(None, "freelist_count", |row| row.get(0))
        .unwrap();
    assert_eq!(free_pages, 0);
}

#[test]
fn directory_backup_scrub_refuses_a_catalog_it_cannot_sanitize() {
    let connection = Connection::open_in_memory().unwrap();
    assert!(strip_directory_bindings(&connection).is_err());
}
