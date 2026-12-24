// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::model::{DocumentProjection, ProjectedNode};

fn node(id: &str, kind: &str, text: &str) -> ProjectedNode {
    ProjectedNode {
        id: id.into(),
        parent: None,
        ordinal: 0,
        depth: 1,
        kind: kind.into(),
        text: text.into(),
        heading: None,
        list_style: None,
        done: false,
        level_name: None,
        name: None,
        icon: None,
        colour: None,
        language: None,
        blob: None,
        mime: None,
        embed: None,
        in_trash: false,
        place: None,
        runs: Vec::new(),
        attrs: Vec::new(),
    }
}

fn projected(
    p: &mut Projections,
    workspace: WorkspaceId,
    nodes: Vec<ProjectedNode>,
    modified: i64,
) -> DocumentId {
    let document = DocumentId::new();
    p.replace(
        &DocumentProjection {
            workspace,
            document,
            source_revision: b"rev".to_vec(),
            nodes,
        },
        1,
        Some(modified),
    )
    .unwrap();
    document
}

/// **A page's card**: its first blocks in reading order with the fields a
/// miniature draws, the bin left out, text cut in characters, and the limit
/// held; a document the projector has not reached is simply absent.
#[test]
fn a_preview_is_the_first_live_nodes_cut_to_a_card() {
    let mut p = Projections::in_memory().unwrap();
    let ws = WorkspaceId::new();
    let mut heading = node("h", "paragraph", "Packing list");
    heading.heading = Some(1);
    let mut task = node("t", "paragraph", "Passport");
    task.list_style = Some("checkbox".into());
    task.done = true;
    let mut binned = node("b", "paragraph", "gone");
    binned.in_trash = true;
    let long = node("l", "paragraph", &"é".repeat(PREVIEW_TEXT_CHARS + 50));
    let page = projected(&mut p, ws, vec![heading, binned, task, long], 7);

    let unseen = DocumentId::new();
    let previews = p.previews(&[unseen, page], 3).unwrap();
    assert_eq!(previews.len(), 1, "an unprojected document is absent");
    let preview = &previews[0];
    assert_eq!(preview.document, page);
    assert_eq!(preview.modified_at, 7);
    let texts: Vec<_> = preview
        .nodes
        .iter()
        .map(|n| n.text.chars().count())
        .collect();
    assert_eq!(
        texts,
        vec![12, 8, PREVIEW_TEXT_CHARS],
        "bin out, cut in characters"
    );
    assert_eq!(preview.nodes[0].heading, Some(1));
    assert!(preview.nodes[1].done);

    let one = p.previews(&[page], 1).unwrap();
    assert_eq!(one[0].nodes.len(), 1, "the limit holds");
}

/// **A canvas's card** keeps where each card sits (schema 9).
#[test]
fn a_canvas_preview_carries_each_cards_place() {
    let mut p = Projections::in_memory().unwrap();
    let mut card = node("c", "paragraph", "Idea");
    card.place = Some(NodePlace {
        x: 10,
        y: 20,
        w: 200,
        h: None,
    });
    let canvas = projected(&mut p, WorkspaceId::new(), vec![card], 1);
    let previews = p.previews(&[canvas], 40).unwrap();
    assert_eq!(
        previews[0].nodes[0].place.map(|p| (p.x, p.y, p.w)),
        Some((10, 20, 200))
    );
}

/// **Every document's last change in a workspace**, and nobody else's.
#[test]
fn modified_times_are_one_workspaces_documents() {
    let mut p = Projections::in_memory().unwrap();
    let (mine, theirs) = (WorkspaceId::new(), WorkspaceId::new());
    let a = projected(&mut p, mine, vec![node("n", "paragraph", "a")], 100);
    let b = projected(&mut p, mine, vec![node("n", "paragraph", "b")], 200);
    let _other = projected(&mut p, theirs, vec![node("n", "paragraph", "c")], 300);
    let mut times = p.modified_times(mine).unwrap();
    times.sort_by_key(|(_, at)| *at);
    assert_eq!(times, vec![(a, 100), (b, 200)]);
}
