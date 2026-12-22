// SPDX-License-Identifier: MPL-2.0
//! One bounded Profile projection per visible subject. Dropping the reply
//! channel retires a read even on a rapid A → B → A switch in a Room.
use super::{
    Bot, BotCommand, BotId, BotLifecycle, BotResponse, BotsLink, Command, Receiver, TryRecvError,
    WorkspaceId, sync_channel,
};
use koru_ai_core::bots::{BotAccess, BotPage, BotScope};
use koru_api_client::Client;
use koru_core::schema::{Parent, WorkspaceDoc};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct Read {
    target: Option<(BotId, u64)>,
    reply: Option<Receiver<Option<Details>>>,
    held: Option<Details>,
}

impl Read {
    pub fn invalidate(&mut self) {
        *self = Self::default();
    }
    pub fn pending(&self) -> bool {
        self.reply.is_some()
    }
    pub fn get(&self, bot: BotId) -> Option<&Details> {
        self.held.as_ref().filter(|d| d.bot == bot)
    }
    pub fn pass(&mut self, link: &BotsLink, bot: BotId, revision: u64) -> bool {
        if self.target != Some((bot, revision)) {
            self.invalidate();
            let (reply, rx) = sync_channel(1);
            if link.send(Command::Profile { bot, reply }) {
                self.target = Some((bot, revision));
                self.reply = Some(rx);
                return true;
            }
            return false;
        }
        let Some(rx) = &self.reply else { return false };
        self.held = match rx.try_recv() {
            Ok(value) => value.filter(|v| v.bot == bot),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        self.reply = None;
        true
    }
}

pub(crate) struct Details {
    pub bot: BotId,
    pub home: WorkspaceId,
    pub model: String,
    pub access: Option<BotAccess>,
    pub instructions: Option<String>,
    pub knowledge: Option<usize>,
    pub memory: Option<BotPage>,
}

impl Details {
    pub fn from_bot(bot: &Bot) -> Self {
        let global = bot
            .summary
            .as_ref()
            .is_some_and(|s| s.scope == BotScope::Profile);
        Self {
            bot: bot.id,
            home: bot.home_workspace,
            model: bot.config.model.requested_model.clone(),
            access: (!global).then_some(bot.access),
            instructions: None,
            knowledge: None,
            memory: None,
        }
    }
}

pub(super) fn details(
    client: &Client,
    root: Option<&std::path::Path>,
    bot: BotId,
) -> Option<Details> {
    let BotResponse::Bot { bot: saved } =
        client.ai().bots(&BotCommand::Read { bot_id: bot }).ok()?
    else {
        return None;
    };
    if saved.id != bot || saved.lifecycle == BotLifecycle::Trashed {
        return None;
    }
    let mut data = Details::from_bot(&saved);
    if let Ok(BotResponse::Library { library }) =
        client.ai().bots(&BotCommand::ReadLibrary { bot_id: bot })
        && library.bot_id == bot
        && library.role == saved.config.role
    {
        data.knowledge = Some(library.knowledge.len());
        data.memory = library.memory;
    }
    data.instructions = instructions(root, &saved.config.role);
    Some(data)
}

// The Bot connection has no document scope. Only the selected Bot's
// saved Role is read, through a separate read-only Store connection.
fn instructions(root: Option<&std::path::Path>, role: &BotPage) -> Option<String> {
    use koru_workspace::explore::{store_document, store_workspace};
    let scopes = &["store.read_documents"];
    let segment = koru_channel::segment();
    let client = match root {
        Some(path) => Client::connect_at_with_scopes(segment, path, scopes),
        None => Client::connect_with_scopes(segment, scopes),
    }
    .ok()?;
    client
        .snapshot(
            store_workspace(koru_core::WorkspaceId::from_uuid(role.workspace.as_uuid())),
            store_document(koru_core::DocumentId::from_uuid(role.document.as_uuid())),
        )
        .ok()
        .and_then(|bytes| WorkspaceDoc::from_snapshot(&bytes).ok())
        .and_then(|doc| excerpt(&doc))
}

// Skip the title and embedded documents. Keep the panel small even when
// the Role is a long page with multiple paragraphs.
fn excerpt(doc: &WorkspaceDoc) -> Option<String> {
    let root = koru_workspace::document_root(doc)?;
    let mut body = String::new();
    for row in doc.children(Parent::Node(root)).ok()?.into_iter().take(32) {
        if matches!(
            doc.kind_of(row),
            Some(koru_core::Kind::Document | koru_core::Kind::File | koru_core::Kind::Trash)
        ) {
            continue;
        }
        let Ok(node) = doc.read(row) else { continue };
        let Some(text) = node.content.as_text() else {
            continue;
        };
        for word in text.split_whitespace() {
            if !body.is_empty() {
                body.push(' ');
            }
            let left = 180usize.saturating_sub(body.chars().count());
            body.extend(word.chars().take(left));
            if word.chars().nth(left).is_some() || body.chars().count() >= 180 {
                body.truncate(body.trim_end().len());
                body.push('…');
                return Some(body);
            }
        }
    }
    (!body.is_empty()).then_some(body)
}
