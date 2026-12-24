// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_api_client::directory_roots::{
    DirectoryIndexStatus, DirectoryMatchedField, DirectoryPath, DirectoryRootId, DirectorySearchHit,
};

fn surface() -> LauncherSurface {
    let mut surface =
        LauncherSurface::for_workspace(ProfileId::new(), WorkspaceId::new(), "Workspace".into());
    surface.set_query_text("needle");
    surface.enable_directory_results();
    surface
}

fn page(name: &str) -> DirectorySearchPage {
    DirectorySearchPage {
        hits: vec![DirectorySearchHit {
            target: DirectoryTarget {
                root: DirectoryRootId::new(),
                relative: DirectoryPath::UnixBytes(name.as_bytes().to_vec()),
            },
            name: name.into(),
            kind: DirectoryEntryKind::File,
            root_label: "Root".into(),
            path_label: name.into(),
            matched_field: DirectoryMatchedField::Contents,
            snippet: "needle".into(),
        }],
        roots: vec![],
        next_offset: None,
    }
}

fn pair(
    surface: &mut LauncherSurface,
) -> (
    std::sync::mpsc::Receiver<Read>,
    std::sync::mpsc::Sender<reader::Answer>,
) {
    let (reader, requests, answers) = Reader::test_pair();
    surface.directory.reader = Some(reader);
    surface.refresh_directory_results();
    (requests, answers)
}

#[test]
fn workspace_search_requires_explicit_desktop_opt_in() {
    let mut surface =
        LauncherSurface::for_workspace(ProfileId::new(), WorkspaceId::new(), "Workspace".into());
    surface.set_query_text("needle");
    assert!(!surface.directory_shown());
    assert!(surface.directory.reader.is_none());
    surface.enable_directory_results();
    assert!(surface.directory_shown());
    assert!(
        surface.directory.reader.is_none(),
        "no-reader/test must never dial a gateway"
    );
    surface.switch_to_profile_scope();
    assert!(!surface.directory_shown());
}

/// A folder match is a line of its own: the keyboard reaches it, `↵` hands
/// the host its typed target, and a new window is refused.
#[test]
fn a_folder_match_is_a_stop_that_opens_its_typed_target_only() {
    let mut surface = surface();
    let page = page("note.txt");
    let target = page.hits[0].target.clone();
    surface.directory.page = Some(page);
    assert!(
        surface
            .lines()
            .iter()
            .flatten()
            .any(|stop| *stop == Stop::Folder(0)),
        "the match is a line the keyboard walks"
    );
    surface.select(Stop::Folder(0));
    surface.request_open(Disposition::NewWindow);
    assert!(surface.take_directory_target().is_none());
    surface.request_open(Disposition::CurrentWindow);
    let selection = surface.take_directory_target().unwrap();
    assert_eq!(selection.target, target);
    assert_eq!(
        selection.match_text.as_deref(),
        Some("needle"),
        "the file opens at what was searched for"
    );
    assert!(surface.take_target().is_none());
    assert!(
        surface.page.hits.is_empty(),
        "local rows never impersonate native hits"
    );
}

/// The section speaks: its heading, and each match by name and place.
#[test]
fn the_folder_section_is_in_the_tree_a_screen_reader_reads() {
    let mut surface = surface();
    surface.directory.page = Some(page("plans.md"));
    surface.lay_out();
    let spoken = format!("{:?}", surface.semantics());
    assert!(spoken.contains("plans.md"), "{spoken}");
}

#[test]
fn replacement_keeps_old_rows_inert_and_discards_stale_answers() {
    let mut surface = surface();
    surface.directory.page = Some(page("old.txt"));
    let (requests, answers) = pair(&mut surface);
    let old = requests.recv().unwrap();
    surface.set_query_text("new query");
    surface.refresh_directory_results();
    let new = requests.recv().unwrap();
    surface.open_directory_result(0, Disposition::CurrentWindow);
    assert!(surface.take_directory_target().is_none());
    answers
        .send(reader::Answer {
            request: old,
            result: Ok(page("stale.txt")),
        })
        .unwrap();
    assert!(!surface.maintain_directory_results(Instant::now()));
    assert_eq!(
        surface.directory.page.as_ref().unwrap().hits[0].name,
        "old.txt"
    );
    answers
        .send(reader::Answer {
            request: new,
            result: Ok(page("new.txt")),
        })
        .unwrap();
    assert!(surface.maintain_directory_results(Instant::now()));
    assert_eq!(
        surface.directory.page.as_ref().unwrap().hits[0].name,
        "new.txt"
    );
}

#[test]
fn global_widening_retires_rows_and_in_flight_local_answers() {
    let mut surface = surface();
    let (requests, answers) = pair(&mut surface);
    let request = requests.recv().unwrap();
    surface.switch_to_profile_scope();
    answers
        .send(reader::Answer {
            request,
            result: Ok(page("late.txt")),
        })
        .unwrap();
    surface.maintain_directory_results(Instant::now());
    assert!(surface.directory.page.is_none());
    assert!(surface.directory_hits().is_empty());
    assert!(requests.try_recv().is_err());
}

#[test]
fn native_tag_filters_do_not_issue_local_queries() {
    let mut surface = surface();
    let (requests, _answers) = pair(&mut surface);
    requests.recv().unwrap();
    surface.set_query_text("#work needle");
    surface.refresh_directory_results();
    assert!(surface.directory.filtered);
    assert!(requests.try_recv().is_err());
    assert!(surface.directory.page.is_none());
    assert!(!surface.refresh_directory_index());
}

#[test]
fn disconnected_worker_has_visible_failure_and_no_endless_poll() {
    let mut surface = surface();
    let (_requests, answers) = pair(&mut surface);
    drop(answers);
    assert!(surface.maintain_directory_results(Instant::now()));
    assert!(!surface.directory.pending);
    assert!(surface.directory.error.is_some());
    assert!(surface.directory_deadline().is_none());
}

/// A newer page that moves the file keeps the keyboard on it.
#[test]
fn the_keyboard_stays_on_its_file_when_a_newer_page_reorders() {
    let mut surface = surface();
    let (requests, answers) = pair(&mut surface);
    let request = requests.recv().unwrap();
    let mut first = page("b.txt");
    first.hits.insert(0, page("a.txt").hits.remove(0));
    let b = first.hits[1].target.clone();
    answers
        .send(reader::Answer {
            request,
            result: Ok(first.clone()),
        })
        .unwrap();
    surface.maintain_directory_results(Instant::now());
    surface.select(Stop::Folder(1));
    assert!(surface.refresh_directory_index());
    let request = requests.recv().unwrap();
    first.hits.reverse();
    answers
        .send(reader::Answer {
            request,
            result: Ok(first),
        })
        .unwrap();
    surface.maintain_directory_results(Instant::now());
    assert_eq!(surface.selected, Some(Stop::Folder(0)));
    assert_eq!(surface.directory_hits()[0].target, b);
}

#[test]
fn stopped_worker_cannot_activate_previous_query_results() {
    let mut surface = surface();
    surface.directory.page = Some(page("old.txt"));
    let (requests, _answers) = pair(&mut surface);
    drop(requests);
    surface.set_query_text("new query");
    surface.refresh_directory_results();
    assert!(surface.directory.page.is_none());
    assert!(surface.directory.error.is_some());
    surface.open_directory_result(0, Disposition::CurrentWindow);
    assert!(surface.take_directory_target().is_none());
}

#[test]
fn unavailable_rows_refuse_to_open_and_partial_scans_keep_the_rest() {
    let mut surface = surface();
    surface.set_directory_warning(Some("index unavailable".into()));
    assert!(surface.directory_status().contains("index unavailable"));
    let mut page = page("offline.txt");
    page.roots.push(DirectoryIndexStatus {
        root: page.hits[0].target.root,
        phase: DirectoryIndexPhase::Unavailable,
        indexed_entries: 1,
        error: None,
    });
    surface.directory.page = Some(page);
    assert!(!surface.directory_openable(0));
    surface.open_directory_result(0, Disposition::CurrentWindow);
    assert!(surface.take_directory_target().is_none());
    surface.directory.page.as_mut().unwrap().roots[0].phase = DirectoryIndexPhase::Failed;
    assert!(surface.directory_openable(0), "partial scans preserve hits");
    surface.open_directory_result(0, Disposition::CurrentWindow);
    assert!(surface.take_directory_target().is_some());
}

#[test]
fn coalesced_explicit_refresh_bypasses_retry_cooldown() {
    let now = Instant::now();
    let deadline = Some(now + Duration::from_secs(1));
    assert!(reader::cooldown_blocks(deadline, now, &[]));
    // The latest request may be typing; the retained explicit command still runs.
    assert!(!reader::cooldown_blocks(
        deadline,
        now,
        &[WorkspaceId::new()]
    ));
    assert!(!reader::cooldown_blocks(Some(now), now, &[]));
}

/// **A file on disk opened lately is in Recent**, after what the gateway
/// remembers, only in its own workspace, and opens as a folder match does.
#[test]
fn recent_files_on_disk_follow_the_gateways_recents_and_open_here() {
    let profile = ProfileId::new();
    let here = WorkspaceId::new();
    let mut surface = LauncherSurface::for_workspace(profile, here, "Workspace".into());
    surface.host_in_app(LauncherFrame::NewTab);
    surface.recents = Some(Vec::new());
    let file = |workspace, name: &str| DirectoryRecent {
        workspace,
        target: page(name).hits[0].target.clone(),
        name: name.into(),
        place: "notes".into(),
    };
    let mine = file(here, "plan.md");
    let both = vec![mine.clone(), file(WorkspaceId::new(), "away.md")];
    assert!(surface.set_directory_recents(both.clone()));
    assert!(
        !surface.set_directory_recents(both),
        "the same list changes nothing"
    );
    let recent_files: Vec<_> = surface
        .lines()
        .into_iter()
        .flatten()
        .filter(|stop| matches!(stop, Stop::RecentFile(_)))
        .collect();
    assert_eq!(
        recent_files,
        vec![Stop::RecentFile(0)],
        "another workspace's file is not here"
    );
    surface.lay_out();
    assert!(format!("{:?}", surface.semantics()).contains("plan.md"));
    surface.select(Stop::RecentFile(0));
    surface.request_open(Disposition::CurrentWindow);
    let chosen = surface.take_directory_target().expect("the file opens");
    assert_eq!(chosen.target, mine.target);
    assert_eq!(chosen.match_text, None);
    surface.clear_recent();
    assert!(
        surface.shown_directory_recents().is_empty(),
        "Clear empties it too"
    );
}
