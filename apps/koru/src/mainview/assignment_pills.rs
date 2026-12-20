// SPDX-License-Identifier: MPL-2.0

//! One active-tab projection for task rows and inline document references.
//! A missing summary uses the authored fallback, including while disconnected.

use super::{Editing, MainView, OpenWhere, TabView};
use koru_ai_core::bots::references::{ReferenceStatus, ReferenceSummary};
use koru_editor::assignments::Caption;
use koru_i18n::{Key, t};
use std::collections::HashMap;
use uuid::Uuid;

impl MainView {
    pub(super) fn visible_assignment_threads(&self) -> Vec<Uuid> {
        let mut threads = Vec::new();
        threads.extend(self.assignment_slot.thread());
        if let Some(leaf) = self.active_editing_leaf_ref() {
            threads.extend(Editing::body(leaf).assignment_threads());
        }
        if let TabView::Tasks(tasks) = &self.tabs().active_tab().view {
            threads.extend(tasks.assignment_threads());
        }
        threads
    }

    pub(super) fn set_assignment_summaries(&mut self, summaries: &[ReferenceSummary]) -> bool {
        self.remember_assignment_summaries(summaries);
        // Only the authorized, target-addressed read may tell us who owns a
        // thread. A pasted pill's label can be stale or user-authored.
        for summary in summaries {
            if let Some(bot) = summary.participants.iter().find(|b| !b.deleted && b.active) {
                self.bot_labels.learn_bot(
                    summary.target.thread(),
                    koru_ai_core::bots::BotId::from_uuid(bot.bot_id),
                    &bot.name,
                );
            }
        }
        let edited = self.tabs().active_tab().edits().map(|id| id.as_uuid()).zip(
            self.active_editing_leaf_ref()
                .and_then(|leaf| Editing::body(leaf).root),
        );
        let captions: HashMap<_, _> = summaries
            .iter()
            .map(|summary| {
                (
                    summary.target.thread().as_uuid(),
                    caption_on(summary, &self.entity_titles, edited),
                )
            })
            .collect();
        let mut changed = self.active_editing_leaf().is_some_and(|leaf| {
            // Being on screen is independent of whether a caret owns focus.
            Editing::set_assignment_captions(leaf, &captions, true)
        });
        if let TabView::Tasks(tasks) = self.active_view() {
            changed |= tasks.set_assignment_captions(&captions);
        }
        changed | self.refresh_assignment_chat(summaries)
    }

    pub(crate) fn take_wants_assignment_open(&mut self) -> Option<(Uuid, OpenWhere)> {
        if let TabView::Tasks(tasks) = self.active_view()
            && let Some(thread) = tasks.take_assignment_open()
        {
            return Some((thread, OpenWhere::SameTab));
        }
        self.active_editing_leaf()
            .and_then(Editing::take_wants_assignment_open)
    }
}

fn compact(title: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = title.chars();
    let mut text: String = chars.by_ref().take(28).collect();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

fn caption_on(
    summary: &ReferenceSummary,
    titles: &HashMap<String, String>,
    edited: Option<(Uuid, koru_core::NodeId)>,
) -> Caption {
    let lang = crate::format::lang();
    let members = summary.participants.iter().filter(|b| !b.deleted);
    let count = members.clone().count();
    let name = if count == 0 && !summary.participants.is_empty() {
        t(lang, Key::RoomPaneHistory).to_owned()
    } else if count > 1 {
        super::assignment::room_bot_count(count, lang)
    } else {
        compact(members.clone().next().map_or("", |b| b.name.as_str()))
    };
    let title = compact(&summary.title);
    let origin = summary.origin.as_ref().and_then(|o| {
        o.node_id.map(koru_core::NodeId::from_uuid).or_else(|| {
            let (doc, root) = edited?;
            (o.entity_kind == "document" && o.document_id == Some(doc)).then_some(root)
        })
    });
    let state = match summary.status {
        ReferenceStatus::Working => Some(Key::AssignmentWorking),
        ReferenceStatus::NeedsYou => Some(Key::AssignmentNeedsYou),
        ReferenceStatus::Stopped => Some(Key::AssignmentStopped),
        ReferenceStatus::Failed => Some(Key::AssignmentFailed),
        ReferenceStatus::Replied if summary.primary_artifact.is_none() => {
            Some(Key::AssignmentReplied)
        }
        _ => None,
    };
    let base = if name.is_empty() {
        title.as_str()
    } else {
        name.as_str()
    };
    let linked = if title.is_empty() || title == base {
        base.to_owned()
    } else {
        format!("{base} · {title}")
    };
    let tail = if let Some(key) = state {
        format!(" · {}", t(lang, key))
    } else if let Some(artifact) = &summary.primary_artifact {
        let live = artifact
            .document_id
            .and_then(|id| titles.get(&id.to_string()));
        let text = live
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&artifact.title);
        let text = if text.trim().is_empty() {
            t(lang, Key::AssignmentUntitledDocument)
        } else {
            text
        };
        let mut detail = format!(" | {}", compact(text));
        if summary.artifact_count > 1 {
            detail.push_str(&format!(" +{}", summary.artifact_count - 1));
        }
        detail
    } else {
        String::new()
    };
    use koru_ai_core::bots::references::ArtifactKind;
    use koru_draw::{icons, pill::AssignmentMark};
    let mark = match summary.status {
        ReferenceStatus::Working => AssignmentMark::Working,
        ReferenceStatus::NeedsYou => AssignmentMark::Attention,
        ReferenceStatus::Stopped | ReferenceStatus::Failed => AssignmentMark::Glyph(icons::WARNING),
        _ => match summary.primary_artifact.as_ref().map(|a| a.kind) {
            Some(kind) => AssignmentMark::Artifact {
                glyph: match kind {
                    ArtifactKind::Document => icons::DOCUMENT,
                    ArtifactKind::Image => icons::IMAGE,
                    ArtifactKind::File => icons::FILE,
                },
                title_bytes: tail.len().saturating_sub(" | ".len()),
            },
            None if summary.status == ReferenceStatus::Replied => {
                AssignmentMark::Glyph(icons::CHECK)
            }
            None => AssignmentMark::None,
        },
    };
    Caption {
        mark,
        avatar: members
            .map(|b| {
                (
                    b.avatar.unwrap_or_default(),
                    b.name.trim_start().chars().next().unwrap_or_default(),
                )
            })
            .collect(),
        origin,
        label: format!("{base}{tail}"),
        linked: format!("{linked}{tail}"),
    }
}

#[cfg(test)]
mod tests;
