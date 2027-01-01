// SPDX-License-Identifier: MPL-2.0

mod act;
mod fake;
mod generations;
mod limits;
mod links;
mod lookup;
mod page;
mod publish;
mod vectors;

use std::collections::BTreeMap;

use crate::assembly::Capture;
use crate::contract::{Begin, Commit, Dir, Kind, ListedPicture};

/// A capture as the extension would send it, with synthetic facts.
pub(crate) fn capture(markdown: &str, pictures: &[(u32, &str)], picture_count: u32) -> Capture {
    let clip_id = uuid::Uuid::new_v4();
    Capture {
        begin: Begin {
            clip_id,
            workspace_id: uuid::Uuid::new_v4(),
            clicked_at: 1_798_675_200_000,
            kind: Kind::Article,
            url: "https://example.org/a".into(),
            title: "A headline".into(),
            site_name: None,
            author: None,
            published: None,
            lang: "en".into(),
            dir: Dir::Ltr,
            still_loading: false,
            text_cut: false,
            picture_count,
        },
        markdown: markdown.into(),
        listed: pictures
            .iter()
            .map(|(index, url)| {
                (
                    *index,
                    ListedPicture {
                        index: *index,
                        url: (*url).into(),
                        loaded: true,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>(),
        commit: Commit {
            clip_id,
            sent: Vec::new(),
            left_out: Vec::new(),
            closed_early: false,
        },
    }
}
