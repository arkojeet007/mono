// SPDX-License-Identifier: MPL-2.0

//! **Trashed Bots and Bot conversations, for the window's Trash** (Bots P1.8
//! S14; P1.7 S9).
//!
//! A Bot is not a workspace document, so its rows reach the Trash by their
//! own road, as a run's do ([`crate::mainview`]'s `run_trash`): this feed
//! reads the owner's Trash filter (`ListLifecycle`, trashed) and the
//! workspace's Bot conversations in Trash (`ListTrashedBotChats`) on its own
//! [`BotsLink`] thread, and hands the Trash view plain rows
//! ([`TrashedBotRow`]). **What a Restore names is the owner's to say**, so
//! it works after a restart: a Bot's Restore names the Trash that holds it
//! (`Bot.held_by`), a conversation's `RestoreChat` the operation that hid it
//! (`trashed_by`), each at the revision the owner last said. A conversation
//! that went with its Bot's own Trash is the Bot's row, and comes back with
//! it; one trashed on its own while its Bot is archived or trashed waits for
//! its Bot (`restore: bot`).
//!
//! **What it cannot do, and says.** A Bot whose Trash the owner does not
//! name has no Restore here. Permanent deletion of a Bot is not built: no
//! row of this feed is ever deleted, and emptying the Trash leaves them,
//! saying so.
//!
//! **Only while a Trash tab is in front.** A hidden feed sends nothing; shown
//! again, it reads once.

use std::collections::HashMap;
use std::path::PathBuf;

use koru_ai_core::ChatId;
use koru_ai_core::bots::{
    Bot, BotChatRestore, BotCommand, BotId, BotLifecycle, BotLifecycleKind, BotLifecycleStage,
    BotRequestId, BotResponse, BotTrashedChat, references::RoomThread,
};
use koru_i18n::{Key as Words, Lang, t};
use koru_store_core::ids::WorkspaceId;

use super::lifecycle::{Finished, restored_or_moved};
use super::link::{Answer, BotsLink, Command, Failure, Reread};

/// What a Bot or Room row of the Trash is.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BotSubject {
    Bot(BotId),
    Chat { bot: BotId, chat: ChatId },
    Room(ChatId),
}

impl BotSubject {
    /// The row's identity in the Trash's table: the Bot's, conversation's, or
    /// Room's own uuid, the way a run's row is the run's.
    pub(crate) fn uuid(self) -> uuid::Uuid {
        match self {
            Self::Bot(bot) => bot.as_uuid(),
            Self::Chat { chat, .. } | Self::Room(chat) => chat.as_uuid(),
        }
    }
}

/// One row, as the Trash view draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrashedBotRow {
    pub subject: BotSubject,
    pub name: String,
    /// Where it came from, in the person's words.
    pub origin: String,
    pub trashed_at_ms: Option<i64>,
    /// Whether Restore can be asked for here: the owner names the Trash it
    /// undoes, and — for a conversation — its Bot is not archived or in
    /// Trash itself.
    pub restorable: bool,
}

/// **What a link's receipt can offer for a Bot conversation in Trash**,
/// from the owner's listing (`list_trashed_bot_chats`, with each entry's
/// `restore` and `bot_held_by`). Restore is offered only where one press
/// brings it back; otherwise the receipt says what must happen first.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkRestore {
    /// Trashed on its own, its Bot active: its own Restore brings it back.
    Conversation { bot: BotId },
    /// It went with its Bot's own Trash: the Bot's Restore brings both
    /// back. One press when the Trash filter lists the Bot, whose revision
    /// that Restore carries.
    WithItsBot { bot: BotId, restorable: bool },
    /// Trashed on its own before its Bot went to the Trash: the Bot's
    /// Restore first, then its own.
    BotFirst,
    /// Its Bot is archived: Unarchive the Bot first, then its own Restore.
    UnarchiveFirst,
    /// The listing does not say what holds its Bot.
    Unknown,
}

impl LinkRestore {
    /// The Bot a press restores, when one press restores it.
    pub(crate) fn press(self) -> Option<BotId> {
        match self {
            Self::Conversation { bot }
            | Self::WithItsBot {
                bot,
                restorable: true,
            } => Some(bot),
            _ => None,
        }
    }

    /// What the receipt says.
    pub(crate) fn words(self) -> Words {
        match self {
            Self::Conversation { .. } | Self::Unknown => Words::BotsLinkInTrash,
            Self::WithItsBot { .. } => Words::BotsLinkInTrashWithBot,
            Self::BotFirst => Words::BotsLinkRestoreBotFirst,
            Self::UnarchiveFirst => Words::BotsLinkUnarchiveFirst,
        }
    }
}

/// What a Restore said, for the window's receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Receipt {
    pub words: String,
}

/// A Restore on its way.
#[derive(Clone, Debug)]
struct Restoring {
    subject: BotSubject,
    name: String,
    source: BotRequestId,
    home: Option<WorkspaceId>,
    /// For a conversation: its title, for the book.
    title: Option<String>,
}

/// What the work is, for a test to count.
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
pub(crate) struct Work {
    pub commands: usize,
}

#[derive(Default)]
pub(crate) struct BotTrash {
    lang: Lang,
    workspace: Option<WorkspaceId>,
    shown: bool,
    fresh: bool,
    seq: u64,
    in_flight: bool,
    listed: Vec<Bot>,
    /// The workspace's Bot conversations in Trash, as last read, and that
    /// read's sequence while it is on its way.
    chats: Vec<BotTrashedChat>,
    /// The workspace's Rooms in Trash, read alongside `chats`.
    rooms: Vec<RoomThread>,
    chats_seq: u64,
    chats_in_flight: bool,
    /// A conversation's Restore asked for before the feed had listed it — a
    /// link's receipt — sent once the listing names it.
    wanted: Option<ChatId>,
    /// A toast can be pressed before Trash has ever been opened. Require
    /// the very same Trash operation when the fresh revision arrives.
    toast_restores: HashMap<BotId, (BotRequestId, String)>,
    toast_room_restores: HashMap<ChatId, (uuid::Uuid, String)>,
    /// **A link led to this conversation in Trash** and the feed had not
    /// listed it: both listings are read, shown or not, and what a Restore
    /// could do is said once they answer ([`Self::take_looked_up`]).
    looking: Option<ChatId>,
    looked_up: Option<(ChatId, Option<LinkRestore>)>,
    /// The last listing stopped at its last page with more to read: not
    /// every Bot conversation in Trash is listed, and the Trash says so.
    chats_more: bool,
    /// Restores by their request, and the Bot reads a conversation's
    /// Restore waits on, by their sequence.
    restoring: HashMap<BotRequestId, Restoring>,
    /// Room Restores on their way, by request id.
    restoring_rooms: HashMap<uuid::Uuid, (ChatId, String)>,
    /// **Deletes forever on their way** (2026-11-24), by their request: the
    /// row and its name.
    deleting: HashMap<BotRequestId, (BotSubject, String)>,
    /// Room permanent deletions on their way, by request id.
    deleting_rooms: HashMap<uuid::Uuid, (ChatId, String)>,
    room_changed: bool,
    reading: HashMap<u64, Restoring>,
    read_seq: u64,
    finished: Vec<Finished>,
    receipts: Vec<Receipt>,
    link: Option<BotsLink>,
    started: bool,
    work: Work,
    /// **When a Trash read that did not answer is read again**, while a
    /// Trash tab is in front: the roster's bounded clock (250 ms doubling
    /// to two seconds). A Trash tab restored at startup reads before Koru AI
    /// is up, or before the Agent has vouched for the window (`forbidden`,
    /// asked again only for [`super::link::UNVOUCHED_LIMIT`]).
    next: Option<std::time::Instant>,
    backoff: std::time::Duration,
    vouching: super::link::Vouching,
}

/// The bounded clock a Trash read that did not answer is asked again on.
const AGAIN_FIRST: std::time::Duration = std::time::Duration::from_millis(250);
const AGAIN_MAX: std::time::Duration = std::time::Duration::from_secs(2);

impl BotTrash {
    /// A feed over a link a test holds the other end of.
    #[cfg(test)]
    pub(crate) fn with_link(link: BotsLink) -> Self {
        Self {
            link: Some(link),
            started: true,
            ..Self::default()
        }
    }

    /// What the owner's two Trash reads would have answered, for a window
    /// test that has no link.
    #[cfg(test)]
    pub(crate) fn listed_for_test(&mut self, bots: Vec<Bot>, chats: Vec<BotTrashedChat>) {
        self.listed = bots;
        self.chats = chats;
    }

    #[cfg(test)]
    pub(crate) fn listed_rooms_for_test(&mut self, rooms: Vec<RoomThread>) {
        self.rooms = rooms;
    }

    #[cfg(test)]
    pub(crate) fn work(&self) -> Work {
        self.work
    }

    pub(crate) fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
    }

    /// **Which workspace the Trash is about**: the window's. Another
    /// workspace's Bots are never this one's.
    pub(crate) fn set_workspace(&mut self, workspace: Option<WorkspaceId>) -> bool {
        if self.workspace == workspace {
            return false;
        }
        self.workspace = workspace;
        self.listed.clear();
        self.chats.clear();
        self.rooms.clear();
        self.wanted = None;
        self.toast_restores.clear();
        self.toast_room_restores.clear();
        self.looking = None;
        self.looked_up = None;
        self.chats_more = false;
        self.fresh = false;
        self.in_flight = false;
        self.chats_in_flight = false;
        self.seq = self.seq.wrapping_add(1);
        self.chats_seq = self.chats_seq.wrapping_add(1);
        true
    }

    /// Start the feed's link, once: the first time a Trash tab is shown, or
    /// a link's Restore is asked for. Nothing under test.
    pub(crate) fn start(&mut self, root: Option<PathBuf>) {
        if !self.started {
            self.started = true;
            self.link = BotsLink::start(root);
        }
    }

    /// **Whether a Trash tab is in front.** Hiding marks the listing stale:
    /// shown again, it reads once.
    pub(crate) fn set_shown(&mut self, shown: bool, root: Option<PathBuf>) {
        if shown {
            self.start(root);
        }
        if self.shown != shown && !shown {
            self.fresh = false;
            // No clock while hidden: shown again, it reads once.
            self.next = None;
            self.backoff = AGAIN_FIRST;
            self.vouching.reset();
        }
        self.shown = shown;
    }

    /// The Trash changed in this window — a Bot tab finished an operation:
    /// read again when shown.
    pub(crate) fn owe_refresh(&mut self) {
        self.fresh = false;
    }

    /// Whether an answer is owed: the one reason the window keeps a wake.
    pub(crate) fn awaiting(&self) -> bool {
        (self.shown && (self.in_flight || self.chats_in_flight || self.next.is_some()))
            || self.restoring_any()
            || self.looking.is_some()
    }

    /// A Restore the person asked for is on its way — from the Trash, or a
    /// link's receipt — and its answer is folded wherever the Trash is.
    fn restoring_any(&self) -> bool {
        if !self.deleting.is_empty() || !self.deleting_rooms.is_empty() {
            return true;
        }
        !self.restoring.is_empty()
            || !self.restoring_rooms.is_empty()
            || !self.reading.is_empty()
            || self.wanted.is_some()
            || !self.toast_restores.is_empty()
            || !self.toast_room_restores.is_empty()
    }

    /// The feed's pass: ask when owed, fold what came back. A hidden feed
    /// asks nothing; it only takes the answer to a Restore the person
    /// asked for. `true` when its rows may have changed.
    pub(crate) fn maintain(&mut self) -> bool {
        if !self.shown {
            // A Restore asked for from a link's receipt reads the listing
            // it needs once, shown or not; nothing else is asked.
            let asked = self.wanted.is_some() && !self.chats_in_flight && self.ask_chats();
            return asked || ((self.restoring_any() || self.looking.is_some()) && self.poll());
        }
        // A read that did not answer, due again.
        if self.next.is_some_and(|at| at <= std::time::Instant::now()) {
            self.next = None;
            self.fresh = false;
        }
        let asked = !self.fresh && self.refresh();
        let answered = self.poll();
        asked || answered
    }

    /// **One of the two Trash reads answered**: an answer stops the clock;
    /// a failure starts it when asking again may help — and, refused as
    /// unvouched, only for a bounded while.
    fn read_answered(&mut self, failure: Option<&Failure>) {
        let Some(failure) = failure else {
            self.vouching.reset();
            if !self.in_flight && !self.chats_in_flight {
                self.next = None;
                self.backoff = AGAIN_FIRST;
            }
            return;
        };
        let now = std::time::Instant::now();
        match self.vouching.read_failed(failure, now) {
            Reread::Again | Reread::Unvouched => {
                if self.next.is_none() {
                    let wait = self.backoff.max(AGAIN_FIRST);
                    self.next = Some(now.checked_add(wait).unwrap_or(now));
                    self.backoff = (wait * 2).min(AGAIN_MAX);
                }
            }
            Reread::Denied | Reread::Final => {}
        }
    }

    fn refresh(&mut self) -> bool {
        let (Some(workspace), Some(link)) = (self.workspace, &self.link) else {
            return false;
        };
        let seq = self.seq.wrapping_add(1);
        if !link.send(Command::Lifecycle {
            seq,
            workspace,
            lifecycle: BotLifecycle::Trashed,
        }) {
            return false;
        }
        self.seq = seq;
        self.fresh = true;
        self.in_flight = true;
        self.work.commands += 1;
        self.ask_chats();
        true
    }

    /// Ask for the workspace's Bot conversations in Trash. `true` when the
    /// read went.
    fn ask_chats(&mut self) -> bool {
        let (Some(workspace), Some(link)) = (self.workspace, &self.link) else {
            return false;
        };
        let seq = self.chats_seq.wrapping_add(1);
        if !link.send(Command::TrashedChats { seq, workspace }) {
            return false;
        }
        self.chats_seq = seq;
        self.chats_in_flight = true;
        self.work.commands += 1;
        true
    }

    fn poll(&mut self) -> bool {
        let Some(link) = &self.link else {
            return false;
        };
        let answers = link.drain();
        let mut changed = false;
        for answer in answers {
            match answer {
                Answer::Lifecycle {
                    seq,
                    workspace,
                    lifecycle: BotLifecycle::Trashed,
                    result,
                } if seq == self.seq && Some(workspace) == self.workspace => {
                    self.in_flight = false;
                    // A read that did not answer keeps what was listed, and
                    // is asked again while shown when that may help.
                    match result {
                        Ok(bots) => {
                            self.listed = bots;
                            self.read_answered(None);
                            for (id, (source, name)) in std::mem::take(&mut self.toast_restores) {
                                let current = self.listed.iter().find(|b| b.id == id);
                                if current.and_then(Self::trash_of) != Some(source) {
                                    self.say(&name, Words::TrashBotRestoreChanged);
                                } else if !self.restore(BotSubject::Bot(id)) {
                                    self.say(&name, Words::TrashBotRestoreNotSent);
                                }
                            }
                        }
                        Err(failure) => {
                            self.read_answered(Some(&failure));
                            for (_, name) in std::mem::take(&mut self.toast_restores).into_values()
                            {
                                self.say(&name, Words::TrashBotRestoreNotSent);
                            }
                        }
                    }
                    self.settle_lookup();
                    changed = true;
                }
                Answer::TrashedChats {
                    seq,
                    workspace,
                    result,
                } if seq == self.chats_seq && Some(workspace) == self.workspace => {
                    self.chats_in_flight = false;
                    // A read that did not answer keeps what was listed, and
                    // is asked again while shown when that may help.
                    match result {
                        Ok(listing) => {
                            self.chats = listing.items;
                            self.rooms = listing
                                .rooms
                                .into_iter()
                                .filter(|r| r.room.workspace_id == workspace.as_uuid())
                                .collect();
                            self.chats_more = listing.more;
                            self.read_answered(None);
                            for (thread, (source, name)) in
                                std::mem::take(&mut self.toast_room_restores)
                            {
                                let current =
                                    self.rooms.iter().find(|r| r.thread == thread.as_uuid());
                                if current.and_then(|r| r.held_by) != Some(source) {
                                    self.say(&name, Words::TrashBotRestoreChanged);
                                } else if !self.restore(BotSubject::Room(thread)) {
                                    self.say(&name, Words::TrashBotRestoreNotSent);
                                }
                            }
                        }
                        Err(failure) => {
                            self.read_answered(Some(&failure));
                            for (_, name) in
                                std::mem::take(&mut self.toast_room_restores).into_values()
                            {
                                self.say(&name, Words::TrashBotRestoreNotSent);
                            }
                        }
                    }
                    if let Some(chat) = self.wanted.take() {
                        self.restore_listed_chat(chat);
                    }
                    self.settle_lookup();
                    changed = true;
                }
                Answer::RoomWrote { request, result } => {
                    if let Some((thread, name)) = self.restoring_rooms.remove(&request) {
                        self.room_restored(thread, &name, result);
                        changed = true;
                    } else if let Some((thread, name)) = self.deleting_rooms.remove(&request) {
                        self.room_deleted(thread, &name, result);
                        changed = true;
                    }
                }
                Answer::Read { seq, bot, result } => {
                    if let Some(restoring) = self.reading.remove(&seq) {
                        self.restore_chat_at(restoring, bot, result);
                        changed = true;
                    }
                }
                Answer::Wrote {
                    request, result, ..
                } => {
                    if let Some(restoring) = self.restoring.remove(&request) {
                        self.restored(request, restoring, result);
                        changed = true;
                    } else if let Some((subject, name)) = self.deleting.remove(&request) {
                        self.deleted(subject, &name, result);
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        changed
    }

    /// The Trash that holds a listed Bot, as the owner names it.
    fn trash_of(bot: &Bot) -> Option<BotRequestId> {
        bot.held_by
            .as_ref()
            .filter(|holder| holder.kind == BotLifecycleKind::Trash)
            .map(|holder| holder.request_id)
    }

    /// **The conversations the Trash lists on their own**: those trashed by
    /// their own operation. One hidden by its Bot's Trash is the Bot's row.
    fn own_chats(&self) -> impl Iterator<Item = &BotTrashedChat> {
        self.chats
            .iter()
            .filter(|entry| entry.trashed_by.kind == BotLifecycleKind::TrashChat)
    }

    /// **What a Restore of `chat` can do now**, from the owner's listing:
    /// `None` while the feed has not listed it.
    pub(crate) fn link_restore(&self, chat: ChatId) -> Option<LinkRestore> {
        let entry = self
            .chats
            .iter()
            .find(|entry| entry.conversation.chat.id == chat)?;
        let bot = entry.conversation.label.bot_id;
        if entry.restore == BotChatRestore::Conversation {
            return Some(LinkRestore::Conversation { bot });
        }
        // The Bot first. What holds it is the entry's `bot_held_by`, or the
        // Trash filter's entry for it.
        let listed = self.listed.iter().find(|listed| listed.id == bot);
        if entry.trashed_by.kind == BotLifecycleKind::Trash {
            return Some(LinkRestore::WithItsBot {
                bot,
                restorable: listed.and_then(Self::trash_of).is_some(),
            });
        }
        Some(match entry.bot_held_by.as_ref().map(|holder| holder.kind) {
            Some(BotLifecycleKind::Archive) => LinkRestore::UnarchiveFirst,
            Some(BotLifecycleKind::Trash) => LinkRestore::BotFirst,
            _ if listed.is_some() => LinkRestore::BotFirst,
            _ => LinkRestore::Unknown,
        })
    }

    /// **A link led to `chat`, in Trash**: what its Restore can do is read
    /// from the owner — both listings, shown or not — unless the feed has
    /// listed it already. `true` when an answer is owed
    /// ([`Self::take_looked_up`]).
    pub(crate) fn look_up(&mut self, chat: ChatId) -> bool {
        if self.link_restore(chat).is_some() {
            return false;
        }
        if self.looking == Some(chat) {
            return true;
        }
        let asked = self.in_flight || self.chats_in_flight || self.refresh();
        if asked {
            self.looking = Some(chat);
        }
        asked
    }

    /// Both listings answered: what the looked-up conversation's Restore
    /// can do, said once.
    fn settle_lookup(&mut self) {
        if self.in_flight || self.chats_in_flight {
            return;
        }
        if let Some(chat) = self.looking.take() {
            self.looked_up = Some((chat, self.link_restore(chat)));
        }
    }

    /// What a link's lookup found, taken once: `None` inside when the
    /// owner's listing does not name the conversation.
    pub(crate) fn take_looked_up(&mut self) -> Option<(ChatId, Option<LinkRestore>)> {
        self.looked_up.take()
    }

    /// Whether the last listing stopped with more pages to read: not every
    /// Bot conversation in Trash is listed.
    pub(crate) fn more_than_listed(&self) -> bool {
        self.chats_more
    }

    /// Whether a Restore of `subject` is on its way already: a second press
    /// sends nothing, so a refused duplicate never reads as the outcome.
    pub(crate) fn restore_from_toast(&mut self, bot: BotId, source: BotRequestId, name: String) {
        if self.restoring_subject(BotSubject::Bot(bot)) {
            return;
        }
        if self.refresh() {
            self.toast_restores.insert(bot, (source, name));
        } else {
            self.say(&name, Words::TrashBotRestoreNotSent);
        }
    }

    pub(crate) fn restore_room_from_toast(
        &mut self,
        thread: ChatId,
        source: uuid::Uuid,
        name: String,
    ) {
        if self.restoring_subject(BotSubject::Room(thread)) {
            return;
        }
        if self.ask_chats() {
            self.toast_room_restores.insert(thread, (source, name));
        } else {
            self.say(&name, Words::TrashBotRestoreNotSent);
        }
    }

    fn restoring_subject(&self, subject: BotSubject) -> bool {
        self.restoring
            .values()
            .chain(self.reading.values())
            .any(|restoring| restoring.subject == subject)
            || matches!(subject, BotSubject::Chat { chat, .. } if self.wanted == Some(chat))
            || matches!(subject, BotSubject::Bot(bot) if self.toast_restores.contains_key(&bot))
            || matches!(
                subject,
                BotSubject::Room(thread)
                    if self.toast_room_restores.contains_key(&thread)
                        || self.restoring_rooms.values().any(|(t, _)| *t == thread)
            )
    }

    fn room_name(&self, room: &RoomThread) -> String {
        let title = room.title.trim();
        if !title.is_empty() {
            return title.to_owned();
        }
        room.room
            .participants
            .first()
            .map(|p| p.name.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| t(self.lang, Words::QueueRoom).to_owned())
    }

    /// **The rows**, newest first: the owner's trashed Bots of the
    /// workspace, its Bot conversations trashed on their own, and its trashed
    /// Rooms.
    pub(crate) fn rows(&self) -> Vec<TrashedBotRow> {
        let mut rows: Vec<TrashedBotRow> = self
            .listed
            .iter()
            .map(|bot| TrashedBotRow {
                subject: BotSubject::Bot(bot.id),
                name: bot.config.name.clone(),
                origin: t(self.lang, Words::TrashBotKind).to_owned(),
                trashed_at_ms: bot
                    .held_by
                    .as_ref()
                    .map(|holder| holder.completed_at_ms)
                    .or(Some(bot.updated_at_ms)),
                restorable: Self::trash_of(bot).is_some(),
            })
            .collect();
        for entry in self.own_chats() {
            let label = &entry.conversation.label;
            rows.push(TrashedBotRow {
                subject: BotSubject::Chat {
                    bot: label.bot_id,
                    chat: entry.conversation.chat.id,
                },
                name: entry.conversation.chat.title.clone(),
                origin: koru_i18n::fill(
                    t(self.lang, Words::TrashBotConversation),
                    &[label.bot_name.as_str()],
                ),
                trashed_at_ms: Some(entry.trashed_at_ms),
                restorable: entry.restore == BotChatRestore::Conversation,
            });
        }
        for room in &self.rooms {
            rows.push(TrashedBotRow {
                subject: BotSubject::Room(ChatId::from_uuid(room.thread)),
                name: self.room_name(room),
                origin: t(self.lang, Words::QueueRoom).to_owned(),
                trashed_at_ms: (room.updated_at_ms > 0).then_some(room.updated_at_ms),
                restorable: room.held_by.is_some(),
            });
        }
        rows.sort_by(|a, b| b.trashed_at_ms.cmp(&a.trashed_at_ms));
        rows
    }

    /// **Restore `subject`** from the Trash. A Bot's Restore names the Trash
    /// the owner says holds it, at the revision the Trash filter said; a
    /// conversation's names the operation that hid it, after a read of its
    /// Bot for the revision. `false` when nothing was sent — a row with no
    /// Restore, or the link would not take it. A conversation the feed has
    /// not listed yet (a link's receipt) is read for first, and restored once
    /// the listing names it.
    pub(crate) fn restore(&mut self, subject: BotSubject) -> bool {
        if self.link.is_none() || self.restoring_subject(subject) {
            return false;
        }
        match subject {
            BotSubject::Bot(id) => {
                let Some(bot) = self.listed.iter().find(|bot| bot.id == id).cloned() else {
                    return false;
                };
                let Some(source) = Self::trash_of(&bot) else {
                    return false;
                };
                let request = BotRequestId::mint();
                let restoring = Restoring {
                    subject,
                    name: bot.config.name.clone(),
                    source,
                    home: Some(bot.home_workspace),
                    title: None,
                };
                self.send_restore(
                    id,
                    request,
                    BotCommand::Restore {
                        request_id: request,
                        bot_id: id,
                        expected_revision: bot.revision,
                        source_request_id: source,
                    },
                    restoring,
                )
            }
            BotSubject::Chat { chat, .. } => {
                if self.link_restore(chat).is_none() {
                    self.wanted = Some(chat);
                    return self.chats_in_flight || self.ask_chats();
                }
                self.restore_listed_chat(chat)
            }
            BotSubject::Room(thread) => {
                let Some(room) = self.rooms.iter().find(|r| r.thread == thread.as_uuid()) else {
                    return false;
                };
                let Some(source) = room.held_by else {
                    return false;
                };
                let name = self.room_name(room);
                let request = uuid::Uuid::new_v4();
                let command = koru_api_client::bot_threads::Command::RestoreRoom {
                    id: request,
                    thread,
                    revision: room.revision,
                    source,
                };
                let Some(link) = &self.link else {
                    return false;
                };
                if !link.send(Command::WriteRoom {
                    request,
                    command: Box::new(command),
                }) {
                    return false;
                }
                self.work.commands += 1;
                self.restoring_rooms.insert(request, (thread, name));
                true
            }
        }
    }

    /// A listed conversation's Restore: its Bot read for the revision, then
    /// `RestoreChat` naming the operation that hid it. Only one the owner
    /// says comes back by its own Restore.
    fn restore_listed_chat(&mut self, chat: ChatId) -> bool {
        let Some(entry) = self
            .chats
            .iter()
            .find(|entry| entry.conversation.chat.id == chat)
            .cloned()
        else {
            return false;
        };
        // **Its Bot comes back first.** One that went with its Bot's own
        // Trash, whose Trash the owner names, comes back with the Bot: that
        // Restore is the one press. Otherwise it is said, never silent.
        match self.link_restore(chat) {
            Some(LinkRestore::Conversation { .. }) | None => {}
            Some(plan) => {
                if let Some(bot) = plan.press() {
                    return self.restore(BotSubject::Bot(bot));
                }
                let why = match plan {
                    LinkRestore::UnarchiveFirst => Words::TrashBotRestoreUnarchiveFirst,
                    _ => Words::TrashBotRestoreBotFirst,
                };
                self.say(&entry.conversation.chat.title, why);
                return true;
            }
        }
        let entry = &entry;
        let bot = entry.conversation.label.bot_id;
        let restoring = Restoring {
            subject: BotSubject::Chat { bot, chat },
            name: entry.conversation.chat.title.clone(),
            source: entry.trashed_by.request_id,
            home: self.workspace,
            title: Some(entry.conversation.chat.title.clone()),
        };
        let seq = self.read_seq.wrapping_add(1);
        let Some(link) = &self.link else {
            return false;
        };
        if !link.send(Command::Read { seq, bot }) {
            return false;
        }
        self.read_seq = seq;
        self.work.commands += 1;
        self.reading.insert(seq, restoring);
        true
    }

    fn send_restore(
        &mut self,
        bot: BotId,
        request: BotRequestId,
        command: BotCommand,
        restoring: Restoring,
    ) -> bool {
        let Some(link) = &self.link else {
            return false;
        };
        if !link.send(Command::Write {
            bot,
            request,
            command: Box::new(command),
        }) {
            return false;
        }
        self.work.commands += 1;
        self.restoring.insert(request, restoring);
        true
    }

    /// A conversation's Bot read answered: its `RestoreChat` goes at that
    /// revision, or the Restore fails in words.
    fn restore_chat_at(&mut self, restoring: Restoring, bot: BotId, result: Result<Bot, Failure>) {
        let BotSubject::Chat { chat, .. } = restoring.subject else {
            return;
        };
        match result {
            Ok(read) if read.id == bot => {
                let request = BotRequestId::mint();
                let command = BotCommand::RestoreChat {
                    request_id: request,
                    bot_id: bot,
                    chat_id: chat,
                    expected_revision: read.revision,
                    source_request_id: restoring.source,
                };
                let name = restoring.name.clone();
                if !self.send_restore(bot, request, command, restoring) {
                    self.say(&name, Words::TrashBotRestoreNotSent);
                }
            }
            // A trashed Bot reads as not found: its conversation comes back
            // with the Bot, or by its own Restore once the Bot is back.
            Err(Failure::Refused(code)) if code == "not_found" => {
                self.say(&restoring.name, Words::TrashBotRestoreBotFirst);
            }
            Err(Failure::Refused(code)) => self.fail(&restoring.name, &code),
            // The Bot's read did not answer: no Restore was sent.
            _ => self.say(&restoring.name, Words::TrashBotRestoreNotSent),
        }
    }

    fn restored(
        &mut self,
        request: BotRequestId,
        restoring: Restoring,
        result: Result<BotResponse, Failure>,
    ) {
        match result {
            Ok(BotResponse::Lifecycle { operation })
                if operation.request_id == request
                    && operation.stage == BotLifecycleStage::Completed =>
            {
                // **Out of the Trash the moment it answered**: its row goes
                // now, not when the re-list answers, so a late second press
                // finds nothing to restore.
                match restoring.subject {
                    BotSubject::Bot(bot) => self.listed.retain(|listed| listed.id != bot),
                    BotSubject::Chat { chat, .. } => self
                        .chats
                        .retain(|entry| entry.conversation.chat.id != chat),
                    BotSubject::Room(chat) => {
                        self.rooms.retain(|room| room.thread != chat.as_uuid());
                        return;
                    }
                }
                let (bot, kind, reverses, chat) = match restoring.subject {
                    BotSubject::Bot(bot) => (
                        bot,
                        BotLifecycleKind::Restore,
                        Some(BotLifecycleKind::Trash),
                        None,
                    ),
                    BotSubject::Chat { bot, chat } => (
                        bot,
                        BotLifecycleKind::RestoreChat,
                        Some(BotLifecycleKind::TrashChat),
                        Some((chat, restoring.title.clone().unwrap_or_default())),
                    ),
                    BotSubject::Room(_) => unreachable!("rooms restore via Answer::RoomWrote"),
                };
                self.finished.push(Finished {
                    bot,
                    name: restoring.name.clone(),
                    home: restoring.home,
                    kind,
                    request,
                    reverses,
                    chat,
                    at_ms: 0,
                    routines: super::routines::control::Restored::of(&operation),
                });
                let words = match restoring.subject {
                    BotSubject::Bot(_) => Words::TrashBotRestored,
                    BotSubject::Chat { .. } => Words::TrashBotChatRestored,
                    BotSubject::Room(_) => Words::TrashBotChatRestored,
                };
                self.receipts.push(Receipt {
                    words: koru_i18n::fill(t(self.lang, words), &[restoring.name.as_str()]),
                });
                self.fresh = false;
            }
            // **The outcome is unknown** — no answer, or one about something
            // else: the Restore may well have happened. Never said as not
            // restored; the listing is read again and shows which.
            Ok(_) | Err(Failure::Unanswered) => {
                self.say(&restoring.name, Words::TrashBotRestoreUnconfirmed);
            }
            // `require_source`'s or `allowed_prior`'s `request_conflict`,
            // `capture_on`'s `revision_conflict`: restored already, or the
            // Bot moved since. Not a failure: the listing read again says
            // what it is now.
            Err(Failure::Refused(code)) if restored_or_moved(&code) => {
                self.say(&restoring.name, Words::TrashBotRestoreChanged);
            }
            Err(Failure::Refused(code)) => self.fail(&restoring.name, &code),
        }
    }

    /// The row named `subject`'s name, as the Trash shows it.
    pub(crate) fn name_of(&self, subject: BotSubject) -> Option<String> {
        self.rows()
            .into_iter()
            .find(|row| row.subject == subject)
            .map(|row| row.name)
    }

    /// **Delete `subject` forever** (Steven, 2026-11-24): a Bot in Trash, or
    /// a conversation trashed on its own. The owner removes it; its row
    /// leaves when it answers. `false` when nothing was sent.
    pub(crate) fn delete_forever(&mut self, subject: BotSubject, by: Option<&str>) -> bool {
        if self.link.is_none()
            || self.restoring_subject(subject)
            || self.deleting.values().any(|(s, _)| *s == subject)
            || matches!(
                subject,
                BotSubject::Room(thread) if self.deleting_rooms.values().any(|(t, _)| *t == thread)
            )
        {
            return false;
        }
        if let BotSubject::Room(thread) = subject {
            let Some(room) = self.rooms.iter().find(|r| r.thread == thread.as_uuid()) else {
                return false;
            };
            let Some(source) = room.held_by else {
                return false;
            };
            let name = self.room_name(room);
            let request = uuid::Uuid::new_v4();
            let command = koru_api_client::bot_threads::Command::PurgeRoom {
                id: request,
                thread,
                revision: room.revision,
                source,
            };
            let Some(link) = &self.link else {
                return false;
            };
            if !link.send(Command::WriteRoom {
                request,
                command: Box::new(command),
            }) {
                return false;
            }
            self.work.commands += 1;
            self.deleting_rooms.insert(request, (thread, name));
            return true;
        }
        let Some(name) = self.name_of(subject) else {
            return false;
        };
        let request = BotRequestId::mint();
        let (bot, command) = match subject {
            BotSubject::Bot(bot) => (
                bot,
                BotCommand::DeleteBotForever {
                    request_id: request,
                    bot_id: bot,
                    deleted_by: by.map(str::to_owned),
                },
            ),
            BotSubject::Chat { bot, chat } => (
                bot,
                BotCommand::DeleteChatForever {
                    request_id: request,
                    bot_id: bot,
                    chat_id: chat,
                },
            ),
            BotSubject::Room(_) => unreachable!("handled above"),
        };
        let Some(link) = &self.link else {
            return false;
        };
        if !link.send(Command::Write {
            bot,
            request,
            command: Box::new(command),
        }) {
            return false;
        }
        self.work.commands += 1;
        self.deleting.insert(request, (subject, name));
        true
    }

    /// What a delete forever answered, said in one sentence.
    fn deleted(&mut self, subject: BotSubject, name: &str, result: Result<BotResponse, Failure>) {
        match result {
            Ok(BotResponse::DeletedForever { .. }) => {
                match subject {
                    BotSubject::Bot(bot) => {
                        self.listed.retain(|listed| listed.id != bot);
                        self.chats
                            .retain(|entry| entry.conversation.label.bot_id != bot);
                    }
                    BotSubject::Chat { chat, .. } => self
                        .chats
                        .retain(|entry| entry.conversation.chat.id != chat),
                    BotSubject::Room(chat) => {
                        self.rooms.retain(|room| room.thread != chat.as_uuid());
                    }
                }
                self.say(name, Words::TrashBotDeleted);
            }
            Ok(_) | Err(Failure::Unanswered) => self.say(name, Words::TrashBotDeleteUnconfirmed),
            Err(failure) if failure.again() => self.say(name, Words::TrashBotDeleteLater),
            Err(_) => self.say(name, Words::TrashBotDeleteRefused),
        }
    }

    /// **A Restore the owner refused**, in one sentence by its code: each
    /// a whole template with the row's name in it — no sentence is put
    /// inside another, and nothing is joined.
    fn fail(&mut self, name: &str, code: &str) {
        let failure = Failure::Refused(code.to_owned());
        let words = match code {
            super::settings::BOT_TRASHED_BOT => Words::TrashBotRestoreBotFirst,
            super::settings::BOT_ARCHIVED => Words::TrashBotRestoreUnarchiveFirst,
            super::settings::BOT_PENDING => Words::TrashBotRestoreBusy,
            _ if failure.again() => Words::TrashBotRestoreLater,
            _ => Words::TrashBotRestoreRefused,
        };
        self.say(name, words);
    }

    /// Say `words` about the row named `name`, and read the Trash again.
    fn say(&mut self, name: &str, words: Words) {
        self.receipts.push(Receipt {
            words: koru_i18n::fill(t(self.lang, words), &[name]),
        });
        self.fresh = false;
    }

    fn room_restored(&mut self, thread: ChatId, name: &str, result: Result<ChatId, Failure>) {
        match result {
            Ok(_) => {
                self.rooms.retain(|r| r.thread != thread.as_uuid());
                self.room_changed = true;
                self.receipts.push(Receipt {
                    words: koru_i18n::fill(t(self.lang, Words::TrashBotChatRestored), &[name]),
                });
                self.fresh = false;
            }
            Err(Failure::Unanswered) => self.say(name, Words::TrashBotRestoreUnconfirmed),
            Err(Failure::Refused(code)) if restored_or_moved(&code) => {
                self.say(name, Words::TrashBotRestoreChanged);
            }
            Err(Failure::Refused(code)) => self.fail(name, &code),
        }
    }

    fn room_deleted(&mut self, thread: ChatId, name: &str, result: Result<ChatId, Failure>) {
        match result {
            Ok(_) => {
                self.rooms.retain(|r| r.thread != thread.as_uuid());
                self.say(name, Words::TrashBotDeleted);
            }
            Err(Failure::Unanswered) => self.say(name, Words::TrashBotDeleteUnconfirmed),
            Err(failure) if failure.again() => self.say(name, Words::TrashBotDeleteLater),
            Err(_) => self.say(name, Words::TrashBotDeleteRefused),
        }
    }

    /// Whether a Room was restored from Trash since the last check, so the
    /// Bots roster refreshes its Rooms listing.
    pub(crate) fn take_room_changed(&mut self) -> bool {
        std::mem::take(&mut self.room_changed)
    }

    /// The Restores that finished, for the window to tell the Bot's tabs and
    /// the roster. Taken once.
    pub(crate) fn take_finished(&mut self) -> Vec<Finished> {
        std::mem::take(&mut self.finished)
    }

    /// What the Restores said, for the window's receipt. Taken once.
    pub(crate) fn take_receipts(&mut self) -> Vec<Receipt> {
        std::mem::take(&mut self.receipts)
    }
}

#[cfg(test)]
mod tests;
