// SPDX-License-Identifier: MPL-2.0

//! **A Bot's settings** (Bots P1.8 S5): what the Bot owner holds, the
//! person's unsaved edits, and the changes on their way.
//!
//! This is the settings region's model, with no drawing and no thread: the
//! Bot tab asks it for the [`Command`] a press means, hands it the link's
//! answers, and draws what it says. Everything a person sees about a change
//! comes from the owner's reply, never from the press:
//!
//! - **Every write carries the revision it read.** The name and the working
//!   folder are an `Update` of the configuration at `expected_revision`;
//!   access is `UpdateAccess` at both revisions; pause and resume at the
//!   Bot's revision.
//! - **Nothing is applied optimistically.** A name or a folder is shown as
//!   saved when the owner answers with the Bot that holds it. Access, pause
//!   and resume are operations the owner holds as pending; each is shown as
//!   *Saving…*, *Pausing…* or *Resuming…* and asked about again
//!   (`ReadOperation`) until the owner says it is accepted, and the Bot is
//!   then read again, so what is shown is the owner's.
//! - **A conflict keeps the person's edit.** `revision_conflict` reads the
//!   Bot again and says the Bot changed elsewhere; the unsaved name or access
//!   choice stays as the person left it, over the current settings.
//! - **A refusal is a sentence by its code**, never the server's English
//!   message ([`refusal_words`]).
//! - **A change that was not answered is the same change when asked again.**
//!   Saving the same thing reuses its request, so a reply that was lost on
//!   the way back cannot become a second change: the owner replays its
//!   receipt.
//! - **What the Bot's read says wins over a settled operation.** A pause or
//!   resume the execution owner refuses as conflicting is settled `rejected`
//!   and renewed by the owner under a request of its own, with the Bot
//!   still as the person asked (`settle_refused_bot_pause`). So `rejected`
//!   is never said by itself: the Bot is read, and only a read that does not
//!   show the change says it was not applied.
//! - **A change still being delivered is said, and waited for.** While the
//!   Bot's read carries `pending_change`, the settings say which change is
//!   on its way to what runs the Bot ([`Settings::delivering_words`]), and
//!   the commands the owner would refuse with `bot_operation_pending` are
//!   inert ([`Settings::delivering`]).

use std::time::{Duration, Instant};

use koru_ai_core::ModelSelection;
use koru_ai_core::bots::{
    Bot, BotAccess, BotCommand, BotOperationKind, BotOperationStatus, BotPage, BotRequestId,
    BotResponse,
};
use koru_i18n::Key as Words;

use super::link::{Command, Failure};

/// How soon an operation the owner holds as pending is asked about again,
/// doubling to [`POLL_MAX`] while it stays pending.
const POLL_FIRST: Duration = Duration::from_millis(250);
const POLL_MAX: Duration = Duration::from_secs(2);

/// The longest name the owner takes (`validate_config`), counted as it
/// counts: bytes.
const NAME_MAX_BYTES: usize = 256;

/// Which change a write is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Name,
    Folder,
    /// The agent-and-model card's model, effort, mode and Fast (S7).
    Model,
    Scope,
    Access,
    Pause,
    Resume,
}

/// What the settings say above their cards, when they have something to say.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    /// The Bot changed elsewhere: its current settings are shown and the
    /// person's edit is kept.
    ChangedElsewhere,
    /// The owner refused, or did not answer: the sentence for why.
    Refused(Words),
}

/// The person's unsaved access choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccessDraft {
    pub access: BotAccess,
    pub pages: Vec<BotPage>,
    /// *May ask other bots* (M6, contract 7.6). Sent only when it differs
    /// from what the owner holds.
    pub may_ask: bool,
}

/// **The person's unsaved agent-and-model choice** (S7): the Bot's model —
/// its agent, the model's id and the level — its mode and Fast, `None`
/// for the agent's own default. What the Bot's next conversations start
/// on; an existing conversation keeps its own (QUESTIONS O23).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModelDraft {
    pub model: ModelSelection,
    pub mode: Option<String>,
    pub fast: Option<bool>,
}

impl ModelDraft {
    /// What the owner holds for `bot`.
    fn held(bot: &Bot) -> Self {
        Self {
            model: bot.config.model.clone(),
            mode: bot.config.mode.clone(),
            fast: bot.config.fast,
        }
    }
}

/// One change on its way.
#[derive(Clone, Debug)]
struct Pending {
    request: BotRequestId,
    /// What was sent, kept so the same change asked again is the same
    /// request.
    command: BotCommand,
    change: Change,
    /// The owner holds it as a pending operation: `ReadOperation` is owed.
    operation: bool,
    /// A command for it is with the link.
    in_flight: bool,
    next_poll: Option<Instant>,
    backoff: Duration,
}

impl Pending {
    /// The question about it went unanswered, or was turned away for now:
    /// asked again at the next step of the clock (doubling to [`POLL_MAX`]).
    fn poll_again(&mut self, now: Instant) {
        self.in_flight = false;
        self.backoff = (self.backoff * 2).min(POLL_MAX);
        self.next_poll = Some(now.checked_add(self.backoff).unwrap_or(now));
    }
}

/// What an answer settled, for the tab to act on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Settled {
    /// The answer was about a change this model holds.
    pub matched: bool,
    /// The owner answered with the Bot as it holds it now.
    pub bot: Option<Bot>,
}

/// **A folder move not done yet** (2026-12-01).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FolderMove {
    /// The Bot is working: the move is asked again until it is not.
    Waiting,
    /// The new folder already holds these names of the Bot's, and `more`
    /// beyond them: nothing moved.
    Clashes {
        folder: String,
        names: Vec<String>,
        more: u32,
    },
    /// **A program holds these open** (2026-12-01): Windows would not move
    /// them; nothing moved. Close it and choose the folder again.
    InUse { folder: String, names: Vec<String> },
}

/// How often a move waiting on a working Bot is asked again.
const MOVE_RETRY: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(crate) struct Settings {
    /// A folder move waiting on the Bot, or refused for clashing names.
    folder_move: Option<FolderMove>,
    bot: Option<Bot>,
    name_draft: Option<String>,
    avatar_draft: Option<u8>,
    access_draft: Option<AccessDraft>,
    model_draft: Option<ModelDraft>,
    pending: Vec<Pending>,
    notice: Option<Notice>,
    read_owed: bool,
    /// The last write the owner did not answer, by its request.
    unanswered: Option<(BotRequestId, BotCommand)>,
    /// **An operation the owner settled `rejected`, waiting for the Bot's
    /// read**: the change and what was sent. The owner may have renewed it
    /// under a request of its own, so only the read says whether it was
    /// applied; until then the change is shown as on its way.
    rejected: Option<(Change, BotCommand)>,
    /// **Why the owner refused a save for its agent**, by the save's
    /// request (`Answer::Reason`, just before the refusal).
    agent_reason: Option<(BotRequestId, String)>,
    /// The agent card's last save was answered, and nothing has been chosen
    /// since: it says *Saved* where *Save* stood.
    model_saved: bool,
}

impl Settings {
    /// **Why the owner is refusing `request` for its agent** — noted just
    /// before the refusal itself is folded.
    pub(crate) fn note_reason(&mut self, request: BotRequestId, reason: String) {
        self.agent_reason = Some((request, reason));
    }

    /// The Bot as the owner last said. **The person's edits are kept**; one
    /// the owner now holds is no longer an edit.
    pub(crate) fn know(&mut self, bot: Bot) {
        if self.avatar_draft == bot.config.avatar {
            self.avatar_draft = None;
        }
        if self.name_draft.as_deref() == Some(bot.config.name.as_str()) {
            self.name_draft = None;
        }
        if self
            .access_draft
            .as_ref()
            .is_some_and(|draft| same_access(draft, &bot))
        {
            self.access_draft = None;
        }
        if self.model_draft.as_ref() == Some(&ModelDraft::held(&bot)) {
            self.model_draft = None;
        }
        // **A change Koru AI did not answer, now read as made** — a save,
        // a pause or a resume, an access change: the read says which, so
        // it is no longer unconfirmed.
        let made = self
            .unanswered
            .as_ref()
            .is_some_and(|(_, command)| read_as_made(command, &bot));
        if made {
            self.unanswered = None;
            if self.notice == Some(Notice::Refused(Words::BotsErrUnreachable)) {
                self.notice = None;
            }
        }
        // **An operation settled `rejected`, now read**: the Bot as read is
        // the answer. One showing the state the person asked for — with or
        // without the owner's renewal still being delivered — was not
        // refused; only one that does not show it says *not applied*.
        if let Some((_, command)) = self.rejected.take()
            && !read_as_made(&command, &bot)
        {
            self.notice = Some(Notice::Refused(Words::BotsErrNotApplied));
        }
        self.bot = Some(bot);
    }

    pub(crate) fn bot(&self) -> Option<&Bot> {
        self.bot.as_ref()
    }

    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(crate) fn cloud_setup_ready(&self) -> bool {
        self.pending.is_empty()
            && self.rejected.is_none()
            && !self.awaits_read()
            && self.model_draft.is_none()
            && !self.delivering()
            && self.folder_move.is_none()
    }

    /// The notice as held. Test only: the region says
    /// [`Self::notice_words`], which words a `bot_operation_pending` refusal
    /// by the change the Bot's read names.
    #[cfg(test)]
    pub(crate) fn notice(&self) -> Option<Notice> {
        self.notice
    }

    /// **Whether the agent card's last save was answered** and nothing has
    /// been chosen since: it says *Saved* where *Save* stood, as a save
    /// whose result shows nowhere else should.
    pub(crate) fn model_saved(&self) -> bool {
        self.model_saved && self.model_draft.is_none()
    }

    /// Whether `change` is on its way: shown as pending, its control inert.
    /// One the owner settled `rejected` is on its way until the Bot's read
    /// says whether it was made.
    pub(crate) fn is_pending(&self, change: Change) -> bool {
        self.pending.iter().any(|pending| pending.change == change)
            || self
                .rejected
                .as_ref()
                .is_some_and(|(rejected, _)| *rejected == change)
    }

    /// **A change of the Bot is still being delivered to what runs it**:
    /// the Bot's read carries `pending_change`. Until it is acknowledged the
    /// owner refuses a pause, resume, settings save or access change with
    /// `bot_operation_pending` (`require_pause_settled`,
    /// `require_policy_settled`), so their controls are inert, and the Bot is
    /// read on the bounded clock until it clears.
    pub(crate) fn delivering(&self) -> bool {
        self.bot
            .as_ref()
            .is_some_and(|bot| bot.pending_change.is_some())
    }

    /// **Which change is still being delivered**, as the Bot's read names
    /// it: one sentence per kind. `None` when the read names none.
    pub(crate) fn delivering_words(&self) -> Option<Words> {
        let change = self.bot.as_ref()?.pending_change.as_ref()?;
        Some(match change.kind {
            BotOperationKind::Pause => Words::BotsDeliveringPause,
            BotOperationKind::Resume => Words::BotsDeliveringResume,
            BotOperationKind::UpdateAccess => Words::BotsDeliveringAccess,
        })
    }

    /// **The settings' sentence above their cards**: the notice, where a
    /// `bot_operation_pending` refusal says which change it waited on when
    /// the Bot's read names one (the general sentence otherwise).
    pub(crate) fn notice_words(&self) -> Option<Words> {
        match self.notice? {
            Notice::ChangedElsewhere => Some(Words::BotsChangedElsewhere),
            Notice::Refused(Words::BotsErrOperationPending) => Some(
                self.delivering_words()
                    .unwrap_or(Words::BotsErrOperationPending),
            ),
            Notice::Refused(words) => Some(words),
        }
    }

    /// **The line saying which change is still being delivered**, when no
    /// notice already says it and the change is not one this model shows as
    /// on its way itself (*Pausing…*, *Saving…*).
    pub(crate) fn delivering_line(&self) -> Option<Words> {
        let words = self.delivering_words()?;
        let own = self.bot.as_ref()?.pending_change.as_ref()?.request_id;
        if self.pending.iter().any(|pending| pending.request == own)
            || self.notice_words() == Some(words)
        {
            return None;
        }
        Some(words)
    }

    /// A read of the Bot is owed — after a conflict, an accepted operation
    /// or a refusal that may mean the Bot moved. Taken once.
    pub(crate) fn take_read_owed(&mut self) -> bool {
        std::mem::take(&mut self.read_owed)
    }

    /// A settled `rejected` waits on the Bot's read: asked again on the
    /// clock if that read does not answer.
    pub(crate) fn awaits_read(&self) -> bool {
        self.rejected.is_some()
    }

    /// **The Bot's read was refused for good**: a settled `rejected` waiting
    /// on it is no longer shown as on its way. Nothing is said of it — the
    /// owner may have renewed it — and the tab says the Bot could not be
    /// read.
    pub(crate) fn read_refused(&mut self) {
        self.rejected = None;
    }

    /// Ask for a read of the Bot: the settings were opened before the tab
    /// knew more than the roster's row.
    pub(crate) fn owe_read(&mut self) {
        self.read_owed = true;
    }

    // ------------------------------------------------------------- name

    /// The name the field shows: the person's edit, or the owner's.
    pub(crate) fn name_shown(&self) -> &str {
        match (&self.name_draft, &self.bot) {
            (Some(draft), _) => draft,
            (None, Some(bot)) => &bot.config.name,
            (None, None) => "",
        }
    }

    pub(crate) fn name_edited(&self) -> bool {
        self.name_draft.is_some()
    }

    /// The field's text after a keystroke. An edit back to the owner's name
    /// is no edit.
    pub(crate) fn edit_name(&mut self, text: &str) {
        let owners = self.bot.as_ref().map(|bot| bot.config.name.as_str());
        self.name_draft = (owners != Some(text)).then(|| text.to_owned());
    }

    pub(crate) fn avatar_shown(&self) -> u8 {
        self.avatar_draft
            .or_else(|| self.bot.as_ref().map(|bot| bot.avatar()))
            .unwrap_or(0)
    }

    pub(crate) fn edit_avatar(&mut self, avatar: u8) {
        let held = self.bot.as_ref().map(|bot| bot.avatar());
        self.avatar_draft = (held != Some(avatar)).then_some(avatar);
    }

    pub(crate) fn identity_dirty(&self) -> bool {
        self.avatar_draft.is_some() || self.name_draft.is_some()
    }

    pub(crate) fn general_dirty(&self) -> bool {
        self.identity_dirty() || self.model_draft.is_some()
    }

    pub(crate) fn general_pending(&self) -> bool {
        self.is_pending(Change::Name) || self.is_pending(Change::Model)
    }

    pub(crate) fn can_save_general(&self) -> bool {
        let Some(bot) = self.bot.as_ref() else {
            return false;
        };
        let name = self.name_shown().trim();
        !self.general_pending()
            && !self.delivering()
            && !name.is_empty()
            && name.len() <= NAME_MAX_BYTES
            && (self.avatar_draft.is_some()
                || self.model_draft.is_some()
                || name != bot.config.name)
    }

    pub(crate) fn discard_general(&mut self) {
        if !self.general_pending() {
            self.name_draft = None;
            self.avatar_draft = None;
            self.model_draft = None;
            self.model_saved = false;
        }
    }

    pub(crate) fn discard_access(&mut self) {
        if !self.is_pending(Change::Access) {
            self.access_draft = None;
        }
    }

    /// Identity and conversation defaults are fields of the same revision.
    /// Send them together so the second edit cannot overwrite the first.
    pub(crate) fn save_general(&mut self) -> Option<Command> {
        if !self.can_save_general() {
            return None;
        }
        let change = if self.identity_dirty() {
            Change::Name
        } else {
            Change::Model
        };
        let bot = self.bot.as_ref()?;
        let mut config = bot.config.clone();
        config.name = self.name_shown().trim().to_owned();
        if let Some(avatar) = self.avatar_draft {
            config.avatar = Some(avatar);
        }
        if let Some(draft) = &self.model_draft {
            config.model = draft.model.clone();
            config.mode = draft.mode.clone();
            config.fast = draft.fast;
        }
        let (bot_id, revision) = (bot.id, bot.revision);
        Some(self.send(change, |request| BotCommand::Update {
            request_id: request,
            bot_id,
            expected_revision: revision,
            config: config.clone(),
        }))
    }

    // ------------------------------------------------ agent and model

    /// The agent and model the card shows: the person's edit, or the
    /// owner's. `None` until the tab holds the Bot.
    pub(crate) fn model_shown(&self) -> Option<ModelDraft> {
        self.model_draft
            .clone()
            .or_else(|| self.bot.as_ref().map(ModelDraft::held))
    }

    /// Whether the agent-and-model choice is an unsaved edit. Test only.
    #[cfg(test)]
    pub(crate) fn model_edited(&self) -> bool {
        self.model_draft.is_some()
    }

    /// The choice after the person changed something in the card's
    /// control. An edit back to what the owner holds is no edit; nothing
    /// changes while a save is on its way.
    pub(crate) fn edit_model(&mut self, draft: ModelDraft) {
        if self.general_pending() {
            return;
        }
        self.model_saved = false;
        let Some(bot) = &self.bot else {
            return;
        };
        self.model_draft = (draft != ModelDraft::held(bot)).then_some(draft);
    }

    // ----------------------------------------------------------- folder

    /// **Whether the folder may change**: only while the owner has neither
    /// begun locking it for a first task nor frozen it, and no change is on
    /// its way.
    pub(crate) fn folder_changeable(&self) -> bool {
        self.bot.as_ref().is_some_and(|bot| {
            bot.folder_lock_request.is_none() && bot.folder_frozen_at_ms.is_none()
        }) && !self.is_pending(Change::Folder)
    }

    /// **Whether the Bot may move to another folder** (2026-12-01): once
    /// its folder is fixed, choosing another moves it, files and all.
    pub(crate) fn folder_movable(&self) -> bool {
        self.bot.is_some() && !self.is_pending(Change::Folder)
    }

    /// Whether a folder may be chosen *now*, either way.
    pub(crate) fn can_choose_folder(&self) -> bool {
        (self.folder_changeable() || self.folder_movable()) && !self.delivering()
    }

    /// The move not done yet, if any.
    pub(crate) fn folder_move(&self) -> Option<&FolderMove> {
        self.folder_move.as_ref()
    }

    /// The folder the person chose in the folder dialog: an `Update` of the
    /// configuration the tab read — the owner's name, not an unsaved edit —
    /// with the new folder.
    pub(crate) fn folder_chosen(&mut self, folder: &std::path::Path) -> Option<Command> {
        if !self.can_choose_folder() || !folder.is_absolute() {
            return None;
        }
        let bot = self.bot.as_ref()?;
        let folder = folder.to_str()?.to_owned();
        if folder == bot.config.working_folder {
            return None;
        }
        self.folder_move = None;
        // **A fixed folder moves** (2026-12-01): the files go with it.
        if !self.folder_changeable() {
            let (bot_id, revision) = (bot.id, bot.revision);
            return Some(self.send(Change::Folder, |request| BotCommand::MoveFolder {
                request_id: request,
                bot_id,
                expected_revision: revision,
                folder: folder.clone(),
            }));
        }
        let mut config = bot.config.clone();
        config.working_folder = folder;
        let (bot_id, revision) = (bot.id, bot.revision);
        Some(self.send(Change::Folder, |request| BotCommand::Update {
            request_id: request,
            bot_id,
            expected_revision: revision,
            config: config.clone(),
        }))
    }

    // ----------------------------------------------------------- access

    /// The access the choice shows: the person's, or the owner's.
    pub(crate) fn access_shown(&self) -> BotAccess {
        match (&self.access_draft, &self.bot) {
            (Some(draft), _) => draft.access,
            (None, Some(bot)) => bot.access,
            (None, None) => BotAccess::Default,
        }
    }

    /// The selected pages the list shows: the person's, or the owner's.
    pub(crate) fn pages_shown(&self) -> &[BotPage] {
        match (&self.access_draft, &self.bot) {
            (Some(draft), _) => &draft.pages,
            (None, Some(bot)) => &bot.selected_pages,
            (None, None) => &[],
        }
    }

    /// Whether this tab holds a page or collaboration policy draft.
    pub(crate) fn access_edited(&self) -> bool {
        self.access_draft.is_some()
    }

    fn draft_access(&mut self, edit: impl FnOnce(&mut AccessDraft)) {
        let Some(bot) = &self.bot else {
            return;
        };
        let mut draft = self.access_draft.clone().unwrap_or_else(|| AccessDraft {
            access: bot.access,
            pages: bot.selected_pages.clone(),
            may_ask: bot.may_ask,
        });
        edit(&mut draft);
        self.access_draft = (!same_access(&draft, bot)).then_some(draft);
    }

    /// One of the two approved choices.
    pub(crate) fn choose_access(&mut self, access: BotAccess) {
        if self.is_pending(Change::Access) {
            return;
        }
        self.draft_access(|draft| draft.access = access);
    }

    /// A page the person selected in the picker. Only a page of the Bot's
    /// home workspace: the owner takes no other (`normalize_pages`).
    pub(crate) fn add_page(&mut self, page: BotPage) -> bool {
        if self.is_pending(Change::Access)
            || self
                .bot
                .as_ref()
                .is_none_or(|bot| bot.home_workspace != page.workspace)
            || self.pages_shown().contains(&page)
        {
            return false;
        }
        self.draft_access(|draft| draft.pages.push(page));
        true
    }

    /// *May ask other bots* as the switch shows it: the person's edit, or
    /// the owner's. On, as a new Bot is, until the Bot is known.
    pub(crate) fn may_ask_shown(&self) -> bool {
        match (&self.access_draft, &self.bot) {
            (Some(draft), _) => draft.may_ask,
            (None, Some(bot)) => bot.may_ask,
            (None, None) => true,
        }
    }

    /// **The switch pressed**: an edit of the access draft, saved with the
    /// card's *Save*. Nothing while an access save is on its way.
    pub(crate) fn toggle_may_ask(&mut self) {
        if self.is_pending(Change::Access) {
            return;
        }
        let next = !self.may_ask_shown();
        self.draft_access(|draft| draft.may_ask = next);
    }

    pub(crate) fn remove_page(&mut self, page: &BotPage) -> bool {
        if self.is_pending(Change::Access) || !self.pages_shown().contains(page) {
            return false;
        }
        self.draft_access(|draft| draft.pages.retain(|kept| kept != page));
        true
    }

    pub(crate) fn global(&self) -> bool {
        self.bot
            .as_ref()
            .and_then(|b| b.summary.as_ref())
            .is_some_and(|s| s.scope == koru_ai_core::bots::BotScope::Profile)
    }

    pub(crate) fn set_scope(&mut self, profile: uuid::Uuid, observed: u64) -> Option<Command> {
        let bot = self.bot.as_ref()?;
        if !bot.lifecycle.is_active()
            || bot.revision != observed
            || !self.pending.is_empty()
            || self.delivering()
        {
            return None;
        }
        let (bot_id, workspace) = (bot.id, bot.home_workspace);
        use koru_ai_core::bots::BotScope;
        let scope = if self.global() {
            BotScope::Workspace
        } else {
            BotScope::Profile
        };
        Some(self.send(Change::Scope, |request_id| BotCommand::SetScope {
            request_id,
            bot_id,
            workspace,
            profile: koru_ai_core::ProfileId::from_uuid(profile),
            expected_revision: observed,
            scope,
        }))
    }

    pub(crate) fn can_save_access(&self) -> bool {
        self.bot.is_some()
            && self.access_draft.is_some()
            && !self.is_pending(Change::Access)
            && !self.delivering()
    }

    /// *Save* on access: `UpdateAccess` at the revisions the tab read.
    pub(crate) fn save_access(&mut self) -> Option<Command> {
        if !self.can_save_access() {
            return None;
        }
        let bot = self.bot.as_ref()?;
        let draft = self.access_draft.clone()?;
        let (bot_id, revision, policy) = (bot.id, bot.revision, bot.policy_revision);
        // **Sent only when the switch changed**, as connections are left out
        // when this card does not change them: an access save that leaves
        // the switch alone carries no `may_ask` and keeps today's command.
        let may_ask = (draft.may_ask != bot.may_ask).then_some(draft.may_ask);
        Some(
            self.send(Change::Access, |request| BotCommand::UpdateAccess {
                may_ask,
                request_id: request,
                bot_id,
                expected_revision: revision,
                expected_policy_revision: policy,
                access: draft.access,
                selected_pages: draft.pages.clone(),
                // This control changes pages only. Leaving connections out
                // keeps every connection grant the Bot holds (M5).
                connections: None,
            }),
        )
    }

    // ------------------------------------------------------------ pause

    /// Whether *Pause bot* / *Resume bot* can send: the Bot known, neither
    /// on its way, and no change of the Bot still being delivered.
    pub(crate) fn can_toggle_pause(&self) -> bool {
        self.bot.is_some()
            && !self.is_pending(Change::Pause)
            && !self.is_pending(Change::Resume)
            && !self.delivering()
    }

    /// *Pause bot* or *Resume bot*, whichever the owner's state calls for.
    pub(crate) fn toggle_pause(&mut self) -> Option<Command> {
        if !self.can_toggle_pause() {
            return None;
        }
        let bot = self.bot.as_ref()?;
        let (bot_id, revision) = (bot.id, bot.revision);
        Some(if bot.paused {
            self.send(Change::Resume, |request| BotCommand::Resume {
                request_id: request,
                bot_id,
                expected_revision: revision,
            })
        } else {
            self.send(Change::Pause, |request| BotCommand::Pause {
                request_id: request,
                bot_id,
                expected_revision: revision,
            })
        })
    }

    // ----------------------------------------------------- the link side

    /// Build `change`'s command and hold it as on its way. The same change
    /// the owner did not answer reuses that request.
    fn send(&mut self, change: Change, command: impl Fn(BotRequestId) -> BotCommand) -> Command {
        let request = match &self.unanswered {
            Some((request, sent)) if command(*request) == *sent => *request,
            _ => BotRequestId::mint(),
        };
        let command = command(request);
        let bot = self
            .bot
            .as_ref()
            .map(|bot| bot.id)
            .expect("a Bot to change");
        self.notice = None;
        self.rejected = None;
        self.pending.retain(|pending| pending.change != change);
        self.pending.push(Pending {
            request,
            command: command.clone(),
            change,
            operation: false,
            in_flight: true,
            next_poll: None,
            backoff: POLL_FIRST,
        });
        Command::Write {
            bot,
            request,
            command: Box::new(command),
        }
    }

    /// The `ReadOperation`s owed by `now`, each marked as with the link.
    pub(crate) fn polls(&mut self, now: Instant) -> Vec<Command> {
        let Some(bot) = self.bot.as_ref().map(|bot| bot.id) else {
            return Vec::new();
        };
        self.pending
            .iter_mut()
            .filter(|pending| {
                (pending.operation || matches!(pending.command, BotCommand::MoveFolder { .. }))
                    && !pending.in_flight
                    && pending.next_poll.is_some_and(|at| at <= now)
            })
            .map(|pending| {
                pending.in_flight = true;
                // A move waiting on a working Bot is asked again as itself.
                let command = if pending.operation {
                    BotCommand::ReadOperation {
                        request_id: pending.request,
                        bot_id: bot,
                    }
                } else {
                    pending.command.clone()
                };
                Command::Write {
                    bot,
                    request: pending.request,
                    command: Box::new(command),
                }
            })
            .collect()
    }

    /// A poll the link would not take: owed again on the next pass.
    pub(crate) fn unsent(&mut self, request: BotRequestId) {
        if let Some(pending) = self.pending.iter_mut().find(|p| p.request == request) {
            pending.in_flight = false;
            if !pending.operation {
                // The write itself never left: nothing is on its way.
                self.pending.retain(|p| p.request != request);
                self.notice = Some(Notice::Refused(Words::BotsErrUnreachable));
            }
        }
    }

    /// When a pass is next owed: the soonest poll, or a short tick while a
    /// command is with the link.
    pub(crate) fn deadline(&self, now: Instant) -> Option<Instant> {
        self.pending
            .iter()
            .filter_map(|pending| {
                if pending.in_flight {
                    now.checked_add(Duration::from_millis(50))
                } else {
                    pending.next_poll
                }
            })
            .min()
    }

    /// **What the owner said about `request`**. A reply about no change
    /// this model holds settles nothing.
    pub(crate) fn answer(
        &mut self,
        request: BotRequestId,
        result: Result<BotResponse, Failure>,
        now: Instant,
    ) -> Settled {
        let Some(index) = self.pending.iter().position(|p| p.request == request) else {
            return Settled::default();
        };
        let mut settled = Settled {
            matched: true,
            bot: None,
        };
        match result {
            // **Nothing moved**: the new folder holds names of the Bot's.
            Ok(BotResponse::FolderNotMoved {
                clashes,
                more,
                in_use,
            }) if self.pending[index].change == Change::Folder => {
                let pending = self.pending.remove(index);
                self.unanswered = None;
                if let BotCommand::MoveFolder { folder, .. } = pending.command {
                    self.folder_move = Some(if in_use.is_empty() {
                        FolderMove::Clashes {
                            folder,
                            names: clashes,
                            more,
                        }
                    } else {
                        FolderMove::InUse {
                            folder,
                            names: in_use,
                        }
                    });
                }
            }
            // **The Bot is working**: the move waits, asked again on the
            // clock until it is not.
            Err(Failure::Refused(code))
                if code == "bot_working"
                    && matches!(self.pending[index].command, BotCommand::MoveFolder { .. }) =>
            {
                let pending = &mut self.pending[index];
                pending.in_flight = false;
                pending.next_poll = Some(now.checked_add(MOVE_RETRY).unwrap_or(now));
                self.folder_move = Some(FolderMove::Waiting);
            }
            Ok(BotResponse::Bot { bot })
                if matches!(
                    self.pending[index].change,
                    Change::Name | Change::Folder | Change::Model | Change::Scope
                ) && self.bot.as_ref().is_none_or(|known| known.id == bot.id) =>
            {
                let saved = self.pending.remove(index);
                if saved.change == Change::Folder {
                    self.folder_move = None;
                }
                self.unanswered = None;
                self.notice = None;
                // Another window may already have moved on after the owner
                // read this receipt. Never roll back a newer Hub revision.
                if self
                    .bot
                    .as_ref()
                    .is_some_and(|current| current.revision > bot.revision)
                {
                    self.read_owed = true;
                    return settled;
                }
                // An acknowledged name is normalized. Keep any newer keystrokes.
                if saved.change == Change::Name
                    && self.name_draft.as_deref().map(str::trim) == Some(bot.config.name.as_str())
                {
                    self.name_draft = None;
                }
                self.know(bot.clone());
                // **The agent card says it was saved**: a mode or a model
                // chosen shows on its chip before *Save*, so the save itself
                // changed nothing a person could see (the second window run).
                self.model_saved = saved.change == Change::Model;
                settled.bot = Some(bot);
            }
            Ok(BotResponse::Operation { operation })
                if operation.request_id == request
                    && matches!(
                        self.pending[index].change,
                        Change::Access | Change::Pause | Change::Resume
                    ) =>
            {
                match operation.status {
                    BotOperationStatus::Pending => {
                        let pending = &mut self.pending[index];
                        let wait = if pending.operation {
                            (pending.backoff * 2).min(POLL_MAX)
                        } else {
                            POLL_FIRST
                        };
                        pending.operation = true;
                        pending.in_flight = false;
                        pending.backoff = wait;
                        pending.next_poll = Some(now.checked_add(wait).unwrap_or(now));
                        self.unanswered = None;
                    }
                    BotOperationStatus::Accepted => {
                        self.pending.remove(index);
                        self.unanswered = None;
                        self.notice = None;
                        self.read_owed = true;
                    }
                    // **Settled `rejected`: the read decides.** The owner
                    // renews a pause or resume its execution owner refused
                    // as conflicting under a request of its own, with the
                    // Bot still as asked (`settle_refused_bot_pause`), so
                    // this request's `rejected` does not say the change was
                    // not made. Held as on its way until the Bot is read.
                    BotOperationStatus::Rejected => {
                        let pending = self.pending.remove(index);
                        self.unanswered = None;
                        self.notice = None;
                        self.rejected = Some((pending.change, pending.command));
                        self.read_owed = true;
                    }
                }
            }
            // **The outcome is unknown**: no answer, or one about something
            // else, which is no answer either. The change may well have
            // been made, so it is never said to be not applied.
            Ok(_) | Err(Failure::Unanswered) => {
                let pending = &mut self.pending[index];
                if pending.operation {
                    // The owner holds the operation; only the question about
                    // it went unanswered. Still pending: ask again later.
                    pending.poll_again(now);
                } else {
                    // Not confirmed: the same change asked again is the same
                    // request (the owner replays it), and the Bot is read
                    // again, so a change that was made shows as made.
                    let pending = self.pending.remove(index);
                    self.unanswered = Some((pending.request, pending.command));
                    self.notice = Some(Notice::Refused(Words::BotsErrUnreachable));
                    self.read_owed = true;
                }
            }
            // **A poll turned away for now** (`ai_worker_saturated`,
            // `workspace_unavailable`, `storage_error`): the question about a
            // change the owner holds as pending, never the change. Still
            // pending, asked again on the clock.
            Err(failure) if self.pending[index].operation && failure.again() => {
                self.pending[index].poll_again(now);
            }
            // **A poll refused for good**: the owner accepted the change as
            // pending, so this refusal's words are not the change's. It is
            // no longer followed here, and the Bot's read says whether it
            // took effect.
            Err(Failure::Refused(_)) if self.pending[index].operation => {
                self.pending.remove(index);
                self.read_owed = true;
            }
            Err(Failure::Refused(code)) => {
                self.pending.remove(index);
                self.unanswered = None;
                // Why, when the engine said (`Answer::Reason`).
                let reason = self
                    .agent_reason
                    .take()
                    .filter(|(noted, _)| *noted == request)
                    .map(|(_, reason)| reason);
                if code == "revision_conflict" {
                    self.notice = Some(Notice::ChangedElsewhere);
                    self.read_owed = true;
                } else if let Some(words) =
                    super::creation::agent_refusal_with(&code, reason.as_deref())
                {
                    // **The agent cannot run**: why, naming it, and what the
                    // person can do — never *That wasn't saved* alone.
                    self.notice = Some(Notice::Refused(words));
                } else {
                    self.notice = Some(Notice::Refused(refusal_words(&code)));
                    // A lock, a missing Bot, an owner that moved or a Bot
                    // archived meanwhile: what is shown may be old.
                    self.read_owed |= matches!(
                        code.as_str(),
                        "folder_locked"
                            | "not_found"
                            | "wrong_owner"
                            | BOT_ARCHIVED
                            | BOT_TRASHED
                            | BOT_TRASHED_BOT
                            | BOT_PENDING
                            // The read names the change it waits on.
                            | BOT_OPERATION_PENDING
                    );
                }
            }
        }
        settled
    }
}

/// Whether the read `bot` shows the change `command` asked for.
fn read_as_made(command: &BotCommand, bot: &Bot) -> bool {
    match command {
        BotCommand::Update { config, .. } => *config == bot.config,
        BotCommand::SetScope { scope, .. } => {
            bot.summary.as_ref().is_some_and(|s| s.scope == *scope)
        }
        BotCommand::Pause { .. } => bot.paused,
        BotCommand::Resume { .. } => !bot.paused,
        BotCommand::UpdateAccess {
            access,
            selected_pages,
            may_ask,
            ..
        } => same_access(
            &AccessDraft {
                access: *access,
                pages: selected_pages.clone(),
                // Not sent: whatever the owner holds is what was asked.
                may_ask: may_ask.unwrap_or(bot.may_ask),
            },
            bot,
        ),
        _ => false,
    }
}

/// Whether `draft` is what the owner holds already. The owner keeps
/// selected pages sorted and without repeats, so they compare as sets.
fn same_access(draft: &AccessDraft, bot: &Bot) -> bool {
    let mut mine = draft.pages.clone();
    mine.sort();
    mine.dedup();
    let mut theirs = bot.selected_pages.clone();
    theirs.sort();
    theirs.dedup();
    draft.access == bot.access && mine == theirs && draft.may_ask == bot.may_ask
}

/// The owner's refusal of any change to an archived Bot (P1.7):
/// `koru_ai_wire::bot_lifecycle_codes::ARCHIVED`, which the app cannot name
/// (it does not depend on `koru-ai-wire`). Its history still reads.
pub(crate) const BOT_ARCHIVED: &str = "bot_archived";
/// The owner's refusal of a change to a conversation in Trash, or to any
/// part of a trashed Bot (P1.7): `koru_ai_wire::bot_lifecycle_codes::TRASHED`.
pub(crate) const BOT_TRASHED: &str = "bot_conversation_trashed";
/// The owner's refusal while a lifecycle operation of the Bot or the
/// conversation is moving or parked: `bot_lifecycle_codes::PENDING`.
pub(crate) const BOT_PENDING: &str = "bot_lifecycle_pending";
/// The owner's refusal of anything a Bot in Trash causes — a change to the
/// Bot, to one of its conversations, a conversation's Restore — since the
/// engine's Trash review fix: the Bot must be restored first.
/// `koru_ai_wire::bot_lifecycle_codes::BOT_TRASHED`, which the app cannot
/// name (it does not depend on `koru-ai-wire`). `bot_conversation_trashed`
/// stays for a conversation in Trash under a live Bot.
pub(crate) const BOT_TRASHED_BOT: &str = "bot_trashed";
/// **An earlier pause, resume or access change of the Bot is still being
/// delivered** to what runs it (`BotError::Settling`): the owner refuses a
/// pause, resume, settings save, access change, Start or lifecycle capture
/// until it is acknowledged, and offers it again at once, so a retry soon
/// succeeds. Retryable; never a reused request id.
pub(crate) const BOT_OPERATION_PENDING: &str = "bot_operation_pending";
pub(crate) const ROUTINE_RETRY_UNSUPPORTED: &str = "routine_retry_unsupported";
/// **The folder chosen is Koru's own data**, or inside it
/// (`koru_ai_wire::bot_creation_codes::FOLDER_RESERVED`), on creation and on
/// a change of folder. Not retryable: another folder is. A folder that does
/// not exist stays `invalid_request`.
pub(crate) const FOLDER_RESERVED: &str = "folder_reserved";

/// **A refusal's sentence in the settings, by its stable code**
/// (`BotError::code`, and the lifecycle's `bot_archived`,
/// `bot_conversation_trashed` and `bot_lifecycle_pending`). The server's
/// message is English developer text and is never shown. Said where the
/// Bot's settings are shown: a revision conflict says the current
/// settings are shown with the edit kept, and a code this build does not
/// know reads as a change that was not applied, its current settings shown.
/// Everywhere else is [`general_refusal_words`].
///
/// `workspace_unavailable` is `BotError::Unavailable`, which the owner
/// answers for more than one cause: the Bot's delegate or the Koru Agent
/// that runs it is not ready (no delegate port, an agent not started), and
/// the server's Store authority maps every Store failure to it too
/// (`apps/koru-ai-server/src/bots.rs`, each `map_err` there). So
/// its sentence names no cause: Koru could not reach what the Bot needs,
/// and asking again may succeed.
pub(crate) fn refusal_words(code: &str) -> Words {
    match code {
        "revision_conflict" => Words::BotsChangedElsewhere,
        // The settings are on screen: the person can check them.
        "invalid_request" => Words::BotsErrInvalid,
        _ => known_refusal(code).unwrap_or(Words::BotsErrNotApplied),
    }
}

/// **A refusal's sentence anywhere the settings are not shown** — the
/// create form, the roster, a tab's lifecycle, the Trash: the same
/// sentences, but none that points at settings on screen. A revision
/// conflict says the Bot changed somewhere else; a code this build does
/// not know says it was not done.
pub(crate) fn general_refusal_words(code: &str) -> Words {
    match code {
        "revision_conflict" => Words::BotsErrRevisionConflict,
        // No settings to check here: only that it was not accepted.
        "invalid_request" => Words::BotsErrInvalidGeneral,
        _ => known_refusal(code).unwrap_or(Words::BotsErrNotDone),
    }
}

/// The sentences true wherever they are said, by code.
fn known_refusal(code: &str) -> Option<Words> {
    Some(match code {
        BOT_ARCHIVED => Words::BotsErrArchived,
        BOT_TRASHED => Words::BotsErrTrashed,
        BOT_TRASHED_BOT => Words::BotsErrBotTrashed,
        BOT_PENDING => Words::BotsErrPending,
        BOT_OPERATION_PENDING => Words::BotsErrOperationPending,
        ROUTINE_RETRY_UNSUPPORTED => Words::BotsErrRoutineRetryUnsupported,
        // Every Bot is paused: new work is refused.
        super::team_pause::TEAM_PAUSED => Words::BotsTeamPausedSend,
        FOLDER_RESERVED => Words::BotsErrFolderReserved,
        "not_found" => Words::BotsErrNotFound,
        "wrong_owner" => Words::BotsErrWrongOwner,
        "workspace_unavailable" => Words::BotsErrNotReady,
        "request_conflict" => Words::BotsErrRequestConflict,
        "folder_locked" => Words::BotsErrFolderLocked,
        "storage_error" => Words::BotsErrStorage,
        // `queue_failure`: the AI worker's queue was full, and the command
        // was never queued.
        "ai_worker_saturated" => Words::BotsErrBusy,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
