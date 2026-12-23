// SPDX-License-Identifier: MPL-2.0

//! **A Bot's quick setup, drawn in its empty main conversation**
//! (QUESTIONS O155, simplified 2026-11-23): the Bot's greeting, and under
//! it a text area for its role with *Save* and *Cancel*. That is all.
//!
//! ```text
//! scroll_y  Bot setup                      the room the chat hands over, the shared scrollbar
//!   row  Bot setup greeting                S3 above and below
//!     Bot face                             decorative: the name beside it says who
//!     col  Bot setup greeting words
//!       Bot setup greeting name            the Bot's name
//!       Bot setup greeting text            *Hi, I'm {name}. What would you like me to do?*
//!       Bot setup role text                the text area, under the greeting's words
//!       Bot setup role status              *Saving…*, or why it was not saved
//!       row  Bot setup role actions        Save, Skip
//! ```
//!
//! **Either way the Bot speaks first** (Steven, 2026-12-03): Save and Skip
//! each send the person's first message — the role as typed, or *Let's skip
//! the role for now…* — and that message asks which Routines the Bot could
//! set up, with three examples. It is the first turn, so Koru's session
//! instructions go out with it, and the Bot's reply asks about Routines
//! ([`first_message`]).
//!
//! **It is a presentation, never a message.** The shared chat hands the tab
//! the room where an empty chat's greeting would be
//! (`koru_ai_ui::owned`, *A host-drawn empty transcript*) and the tab paints
//! this tree there. Nothing of it reaches the transcript, the stored chat
//! or a request; the composer under it is the ordinary composer and keeps
//! the keyboard until a control here is focused.
//!
//! **Where it shows**: the Bot's main conversation, read and empty, on an
//! active Bot whose Role page is empty, while the setup has not ended on
//! this install ([`crate::bots::onboard`]). Save (once the Store took it),
//! Skip and a first message each end it for good.
//!
//! **What it writes**: Save leaves one [`RoleWrite`] for the window, which
//! replaces the Role page's text off its thread.
//!
//! Every control is a shared component hosted as a leaf ([`super::controls`])
//! or an element; every size and color is a token.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use koru_ai_core::bots::BotLifecycle;
use koru_draw::el::{El, Frame, FrameCx, Key, Object, Role, col, leaf, row, scroll_y, text};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme::{Ink, Space, roles};
use koru_i18n::{Key as Words, Lang, fill, t};
use koru_ui::button::ActionStyle;
use koru_ui::text_field::{TextArea, Typed};
use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

use super::controls::AreaLeaf;
use super::region::{Control, ControlRole, line};
use super::{BotView, SURFACE};
use crate::bots::faces::{self, FaceLeaf};
use crate::bots::onboard::{RoleRead, RoleSave, RoleWrite, Setup};

/// The whole presentation: the scroll viewport over the chat's room.
pub(crate) const SETUP: Key = Key::surface(SURFACE, "setup");
pub(crate) const GREETING: Key = Key::surface(SURFACE, "setup-greeting");
pub(crate) const ROLE_FIELD: Key = Key::surface(SURFACE, "setup-role");
/// *Saving…*, or the failure's sentence.
pub(crate) const ROLE_STATUS: Key = Key::surface(SURFACE, "setup-role-status");
pub(crate) const SAVE_ROLE: Key = Key::surface(SURFACE, "setup-save-role");
/// *Skip*: no role for now, and the first message goes anyway.
pub(crate) const SKIP: Key = Key::surface(SURFACE, "setup-skip");

/// **The person's first message, from Save or Skip** (Steven, 2026-12-03:
/// "even if the user presses cancel, send" something, "important is the
/// system message to go out and so we can move on"; 2026-12-06: ask for ideal
/// hourly, daily, or weekly routines tailored to the role and its goals, or
/// clarifying questions when the role or goals aren't clear — no canned
/// examples).
pub(crate) fn first_message(lang: Lang, role: Option<&str>) -> String {
    let opening = match role.map(str::trim).filter(|role| !role.is_empty()) {
        Some(role) => role.to_owned(),
        None => t(lang, Words::BotsSetupSkipMessage).to_owned(),
    };
    format!("{opening}\n\n{}", t(lang, Words::BotsSetupRoutinesRequest))
}
/// Whether `key` is one of the setup's own.
pub(crate) fn is_setup_key(key: Key) -> bool {
    match key.object {
        Object::Surface(SURFACE) => key.part == "setup" || key.part.starts_with("setup-"),
        _ => false,
    }
}

/// **The setup's place in a Bot tab**: its state, its text area and where
/// the chat last put the room. Boxed in the tab, which is moved by value
/// and kept small.
#[derive(Default)]
pub(crate) struct Card {
    pub(crate) setup: Setup,
    /// The role's text area, made the first time it is drawn.
    field: RefCell<Option<Rc<RefCell<TextArea>>>>,
    /// The presentation's scroll offset; layout clamps it.
    scroll: Cell<f32>,
    /// The room the chat gave at the last draw, in the tab's coordinates:
    /// `None` whenever the setup is not what shows.
    area: Cell<Option<Rect>>,
    /// The main conversation was seen read and empty while the setup was
    /// on offer: the first message after that ends the setup.
    seen_empty: bool,
    /// The keyboard moved: the next layout brings its control into view.
    pub(super) reveal: Cell<bool>,
    /// The window's caret blink at the last draw: `true` until one says.
    pub(super) caret_off: Cell<bool>,
}

impl BotView {
    // --------------------------------------------------- when it shows

    /// The name the setup says: the Bot's.
    fn setup_name(&self) -> String {
        self.facts
            .as_ref()
            .map(|facts| facts.name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.words(Words::BotsTabUnnamed))
    }

    /// **Whether the tab asks the chat for the empty transcript's room**:
    /// an active Bot's main conversation, shown, with the setup not over
    /// on this install. The chat then gives the room only while the
    /// conversation is read and holds nothing.
    pub(super) fn setup_wanted(&self) -> bool {
        let Some(facts) = &self.facts else {
            return false;
        };
        self.create.is_none()
            && !facts.trashed
            && !facts.archived
            && facts.main_chat == self.chat
            && self.shows_conversation()
            && !self.settings_open
            && !self.list_covers()
            && self.card.setup.active()
    }

    /// Whether the setup is what shows in the conversation's room, as of
    /// the last draw.
    pub(crate) fn setup_shown(&self) -> bool {
        self.card.area.get().is_some() && self.setup_wanted()
    }

    /// **The setup's part of a shown tab's pass**: tell the chat whether
    /// the tab draws its empty transcript, and end the setup once the main
    /// conversation, seen empty, holds a message. `true` when anything
    /// changed.
    pub(super) fn setup_pass(&mut self) -> bool {
        let wanted = self.setup_wanted();
        let on_main = self
            .facts
            .as_ref()
            .is_some_and(|facts| facts.main_chat == self.chat);
        // Whether the Role page is empty, asked once: the card is offered
        // only for a Role nobody has written.
        let mut asked = false;
        if on_main
            && self.create.is_none()
            && let Some(bot) = self.settings.bot()
            && bot.lifecycle == BotLifecycle::Active
        {
            asked = self.card.setup.read_role(bot.id, bot.config.role.clone());
        }
        let Some(conversation) = self.conversation_mut() else {
            return asked;
        };
        let mut changed = conversation.host_empty_transcript(wanted) || asked;
        let empty = conversation.transcript_is_empty();
        if !on_main {
            return changed;
        }
        match empty {
            // Only while the setup is on offer: a conversation that was
            // empty before the window said so ends nothing.
            Some(true) => self.card.seen_empty = wanted,
            Some(false) if self.card.seen_empty => {
                self.card.seen_empty = false;
                if self.card.setup.sent() {
                    if let Some(conversation) = self.conversation_mut() {
                        conversation.host_empty_transcript(false);
                    }
                    changed = true;
                }
            }
            _ => {}
        }
        changed
    }

    /// **Take the room the chat gives**, once the conversation is placed:
    /// from the tab's draw, which is the only place the setup is laid out.
    /// A control of the setup that had the keyboard gives it back when the
    /// setup no longer shows.
    pub(super) fn place_setup(&mut self) {
        let wanted = self.setup_wanted();
        let area = match self.conversation_mut() {
            Some(conversation) if wanted => conversation.hosted_empty_area(),
            _ => None,
        };
        self.card.area.set(area);
        if area.is_none() {
            if self.focus.is_some_and(is_setup_key) {
                self.focus = None;
            }
            if self.hot.is_some_and(is_setup_key) {
                self.hot = None;
            }
        }
        let held = area.is_some() && self.focus.is_some_and(is_setup_key);
        if let Some(conversation) = self.conversation_mut() {
            conversation.set_host_keyboard(held);
        }
    }

    /// Lay the conversation and the setup out as a draw does, without
    /// drawing: what input reads between two draws under test.
    #[cfg(test)]
    pub(crate) fn settle_setup(&mut self) {
        let area = self.with_frame(|_, frame| self.conversation_area(frame));
        self.place_conversation(area);
        self.setup_pass();
        self.place_setup();
    }

    // ------------------------------------------------- the window's side

    /// The window's word on whether this Bot's setup was ended on this
    /// install. `true` when what shows may have changed.
    pub(crate) fn tell_setup(&mut self, dismissed: bool) -> bool {
        self.card.setup.tell(dismissed)
    }

    /// The setup ended here: for the window's book. Taken once.
    pub(crate) fn take_setup_ended(&mut self) -> bool {
        self.card.setup.take_ended()
    }

    /// The Role write Save left, for the window's worker. Taken
    /// once.
    pub(crate) fn take_role_write(&mut self) -> Option<RoleWrite> {
        self.card.setup.take_write()
    }

    /// **The window's worker answered a Role write.** `true` when it was
    /// the write on its way.
    pub(crate) fn role_written(&mut self, serial: u64, ok: bool) -> bool {
        let answered = self.card.setup.written(serial, ok);
        // **Saved: what was typed is the first message too** (Steven,
        // 2026-11-23: "I should have seen" it sent, and the Bot's answer).
        // The Role page holds it from now on; the Bot reads it on its turn.
        if answered && ok {
            let text = first_message(self.lang, Some(self.card.setup.text()));
            if let Some(conversation) = self.conversation_mut() {
                conversation.send_to_bot(&text);
            }
        }
        answered
    }

    /// Whether a Role write or a Role read is with the window's worker.
    pub(crate) fn role_saving(&self) -> bool {
        self.card.setup.role_save() == RoleSave::Saving || self.card.setup.reading_role()
    }

    /// The Role read the setup left, for the window's worker. Taken once.
    pub(crate) fn take_role_read(&mut self) -> Option<RoleRead> {
        self.card.setup.take_read()
    }

    /// **The window's worker answered a Role read**: whether the page has
    /// nothing under its title, or `None` when the read failed.
    pub(crate) fn role_read(&mut self, serial: u64, blank: Option<bool>) -> bool {
        self.card.setup.role_read(serial, blank)
    }

    /// **The worker found the Role page written** when it went to save:
    /// nothing was written and the setup is over for this Bot.
    pub(crate) fn role_found_written(&mut self, serial: u64) -> bool {
        self.card.setup.found_written(serial)
    }

    /// The tab was hidden: a Role read that failed is asked again when it
    /// is next shown.
    pub(super) fn setup_hidden(&mut self) {
        self.card.setup.retry_role_read();
    }

    /// The window's caret blink, for the text area's caret.
    pub(super) fn setup_caret(&self, on: bool) {
        self.card.caret_off.set(!on);
        if let Some(create) = self.create.as_deref() {
            create.caret_off.set(!on);
        }
    }

    /// The setup's state. Test only.
    #[cfg(test)]
    pub(crate) fn setup(&self) -> &Setup {
        &self.card.setup
    }

    // ----------------------------------------------------------- frame

    /// The role's text area, on the engine the caller holds.
    fn setup_field_with(&self, engine: &mut TextEngine) -> Rc<RefCell<TextArea>> {
        self.card
            .field
            .borrow_mut()
            .get_or_insert_with(|| {
                let mut area = TextArea::new(engine, koru_draw::theme::role::row());
                area.set_text(engine, self.card.setup.text());
                Rc::new(RefCell::new(area))
            })
            .clone()
    }

    /// The role's text area, outside a layout.
    fn setup_field(&self) -> Rc<RefCell<TextArea>> {
        crate::input_engine::with(|engine| self.setup_field_with(engine))
    }

    /// Put `words` in the text area, and in the setup's state.
    fn setup_fill(&mut self, words: &str) -> bool {
        let input = self.setup_field();
        crate::input_engine::with(|engine| input.borrow_mut().set_text(engine, words));
        self.card.setup.edit(words)
    }

    /// The line under the text area: a write on its way, or a failure.
    fn setup_role_status(&self) -> Option<(String, Ink)> {
        match self.card.setup.role_save() {
            RoleSave::Idle => None,
            RoleSave::Saving => Some((self.words(Words::BotsSaving), Ink::Hint)),
            RoleSave::Failed => Some((self.words(Words::BotsSetupRoleFailed), Ink::Accent)),
        }
    }

    /// Whether Save would write: there are words, no write is on its way,
    /// and the tab holds the Bot, active, as its owner does.
    fn setup_can_save_role(&self) -> bool {
        self.card.setup.can_save()
            && self
                .settings
                .bot()
                .is_some_and(|bot| bot.lifecycle == BotLifecycle::Active)
    }

    /// **The setup as elements**, in the room the chat gives: the greeting,
    /// and under its words the text area, Save and Cancel.
    pub(crate) fn setup_tree(&self, engine: &mut TextEngine) -> El {
        let name = self.setup_name();
        let title = fill(t(self.lang, Words::BotsSetupTitle), &[name.as_str()]);
        let input = self.setup_field_with(engine);
        let mut words = col("Bot setup greeting words")
            .fill()
            .gap(Space::S2)
            .child(
                text(name.clone())
                    .named("Bot setup greeting name")
                    .role(roles::ROW)
                    .emphasis(true)
                    .truncate(),
            )
            .child(
                text(fill(
                    t(self.lang, Words::BotsSetupGreeting),
                    &[name.as_str()],
                ))
                .named("Bot setup greeting text")
                .id(GREETING)
                .role(roles::UI)
                .wrap(),
            )
            .child(
                leaf(
                    "Bot setup role text",
                    AreaLeaf {
                        input,
                        placeholder: self.words(Words::BotsSetupRolePlaceholder),
                        focused: self.focus == Some(ROLE_FIELD),
                        caret_on: !self.card.caret_off.get(),
                    },
                )
                .semantic()
                .id(ROLE_FIELD)
                .hit()
                .focusable()
                .action(koru_draw::el::Action::Click)
                .action(koru_draw::el::Action::Focus)
                .semantics(Role::TextInput)
                .name_text(fill(
                    t(self.lang, Words::BotsSetupRoleLabel),
                    &[name.as_str()],
                )),
            );
        if let Some((status, ink)) = self.setup_role_status() {
            words = words.child(line("Bot setup role status", ROLE_STATUS, status, ink));
        }
        let save = if self.card.setup.role_save() == RoleSave::Failed {
            Words::BotsRetry
        } else {
            Words::BotsSave
        };
        words = words.child(
            row("Bot setup role actions")
                .gap(Space::S2)
                .items_center()
                .child(self.button(
                    engine,
                    "Bot setup save role",
                    SAVE_ROLE,
                    self.words(save),
                    ActionStyle::Primary,
                    !self.setup_can_save_role(),
                ))
                .child(self.button(
                    engine,
                    "Bot setup skip",
                    SKIP,
                    self.words(Words::BotsSetupSkip),
                    ActionStyle::Ghost,
                    self.card.setup.role_save() == RoleSave::Saving,
                )),
        );
        let face = self.facts.as_ref().map_or(0, |facts| facts.avatar);
        scroll_y("Bot setup")
            .id(SETUP)
            .offset(self.card.scroll.get())
            .scrollbar()
            .semantics(Role::Group)
            .name_text(title)
            .child(
                row("Bot setup greeting")
                    .pad_y(Space::S3)
                    .gap(Space::S3)
                    .items_start()
                    // Its face, decorative: the name beside it says who.
                    .child(
                        leaf(
                            "Bot face",
                            FaceLeaf {
                                face,
                                name: name.clone(),
                                pose: self.face_pose,
                                live: None,
                                badge: None,
                                size: faces::ROW_FACE,
                            },
                        )
                        .decorative(),
                    )
                    .child(words),
            )
    }

    /// The setup laid out in its room, when it shows: the one frame its
    /// paint, its pointer, its keyboard order and its published tree read.
    pub(super) fn setup_layout(&self, engine: &mut TextEngine) -> Option<(El, Frame)> {
        if !self.setup_shown() {
            return None;
        }
        let area = self.card.area.get()?;
        let lay = |engine: &mut TextEngine| {
            let tree = self.setup_tree(engine);
            let frame = tree.layout(
                engine,
                &mut self.cache.borrow_mut().text,
                area,
                FrameCx::root().with_interaction(self.interaction()),
            );
            (tree, frame)
        };
        let mut laid = lay(engine);
        // The keyboard moved: its control comes into view.
        if self.card.reveal.replace(false)
            && let Some(focus) = self.focus.filter(|key| is_setup_key(*key))
            && let Some((_, offset)) = laid.1.reveal(focus)
            && offset != self.card.scroll.get()
        {
            self.card.scroll.set(offset);
            laid = lay(engine);
        }
        if let Some((_, offset)) = laid.1.node(SETUP).and_then(|node| node.scroll) {
            self.card.scroll.set(offset);
        }
        Some(laid)
    }

    /// The setup's frame, as input and accessibility read it.
    pub(crate) fn setup_frame<R>(&self, read: impl FnOnce(&Frame) -> R) -> Option<R> {
        crate::input_engine::with(|engine| self.setup_layout(engine)).map(|(_, frame)| read(&frame))
    }

    /// The setup's focusable, enabled controls, in the order they are
    /// drawn: where Tab goes after the tab's own.
    pub(super) fn setup_focus_order(&self) -> Vec<Key> {
        self.setup_frame(super::region::focus_order)
            .unwrap_or_default()
    }

    // ---------------------------------------------------------- acting

    /// Save: one write for the window. The setup ends when it lands.
    fn setup_save_role(&mut self) -> bool {
        if !self.setup_can_save_role() {
            return false;
        }
        let Some(bot) = self.settings.bot() else {
            return false;
        };
        let (id, page, title) = (bot.id, bot.config.role.clone(), bot.config.name.clone());
        let before = self.words(Words::BotsSetupHistoryBefore);
        let after = self.words(Words::BotsSetupHistoryAfter);
        self.card.setup.save(id, page, title, before, after)
    }

    /// **Skip**: the setup ends with no role written, and the first
    /// message goes to the Bot all the same.
    fn setup_skip(&mut self) -> bool {
        if !self.card.setup.cancel() {
            return false;
        }
        let text = first_message(self.lang, None);
        if let Some(conversation) = self.conversation_mut()
            && !conversation.send_to_bot(&text)
        {
            tracing::warn!(target: "koru::bots", "setup skip: the first message was not sent");
        }
        true
    }

    /// **Do what pressing `key` asks.** `true` when anything changed.
    pub(super) fn setup_act(&mut self, key: Key) -> bool {
        if key == SAVE_ROLE {
            self.setup_save_role()
        } else if key == SKIP {
            self.setup_skip()
        } else {
            false
        }
    }

    // ----------------------------------------------------------- input

    fn setup_room(&self, x: f32, y: f32) -> bool {
        self.card.area.get().is_some_and(|area| area.contains(x, y))
    }

    /// **A press in the setup's room**, which the chat handed over because
    /// nothing of its own was over it. The text area takes the caret; a button
    /// acts and, as everywhere in the tab, takes no keyboard ring from a
    /// pointer.
    pub(super) fn setup_press(&mut self, x: f32, y: f32) -> bool {
        let hit = self
            .setup_frame(|frame| {
                let key = frame.hit_at(x, y)?;
                let node = frame.node(key)?;
                Some((key, node.rect, node.disabled))
            })
            .flatten();
        let Some((key, rect, disabled)) = hit else {
            return false;
        };
        self.pressed = Some(key);
        if key == ROLE_FIELD {
            self.focus = Some(ROLE_FIELD);
            let input = self.setup_field();
            crate::input_engine::with(|engine| input.borrow_mut().click(engine, rect, x, y));
            return true;
        }
        if disabled || key == SETUP {
            return true;
        }
        self.setup_act(key);
        true
    }

    /// The pointer over the setup: what is lit, and a drag in the text
    /// area. `(in the setup's room, what is lit changed)`.
    pub(super) fn setup_move(&mut self, x: f32, y: f32) -> (bool, bool) {
        if !(self.setup_shown() && self.setup_room(x, y)) {
            let was = self.hot.is_some_and(is_setup_key);
            if was {
                self.hot = None;
            }
            return (false, was);
        }
        let (hot, field) = self
            .setup_frame(|frame| {
                (
                    frame.hit_at(x, y),
                    frame.node(ROLE_FIELD).map(|node| node.rect),
                )
            })
            .unwrap_or((None, None));
        let mut changed = self.hot != hot;
        self.hot = hot;
        if self.pressed == Some(ROLE_FIELD)
            && let Some(rect) = field
        {
            let input = self.setup_field();
            changed |=
                crate::input_engine::with(|engine| input.borrow_mut().drag(engine, rect, x, y));
        }
        (true, changed)
    }

    pub(super) fn setup_release(&mut self) {
        if let Some(input) = self.card.field.borrow().as_ref() {
            input.borrow_mut().release();
        }
    }

    /// The wheel over the setup scrolls it. `true` when it was over it.
    pub(super) fn setup_scroll(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if !(self.setup_shown() && self.setup_room(x, y)) {
            return false;
        }
        // Layout clamps it to what there is to scroll.
        self.card.scroll.set((self.card.scroll.get() + dy).max(0.0));
        true
    }

    /// **A key while one of the setup's controls has the keyboard.** `None`
    /// when none has it, and for Tab and Escape, which are the tab's own
    /// (the walk, and giving the keyboard back to the conversation).
    pub(super) fn setup_key(
        &mut self,
        key: &WinitKey,
        typed: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        let focus = self.focus.filter(|key| is_setup_key(*key))?;
        if matches!(key, WinitKey::Named(NamedKey::Tab | NamedKey::Escape)) {
            return None;
        }
        // **Ctrl+Enter saves** (Cmd+Enter on a Mac; Steven, 2026-11-23):
        // Enter alone is a new line in the role.
        if focus == ROLE_FIELD
            && matches!(key, WinitKey::Named(NamedKey::Enter))
            && koru_keys::primary_only(mods)
        {
            return Some(self.setup_save_role());
        }
        if focus == ROLE_FIELD {
            let input = self.setup_field();
            let handled = crate::input_engine::with(|engine| {
                input.borrow_mut().key(engine, key, typed, mods)
            });
            let text = input.borrow().raw_text().to_owned();
            self.card.setup.edit(&text);
            return Some(matches!(handled, Typed::Handled));
        }
        if mods.control_key() || mods.alt_key() || mods.super_key() {
            return Some(false);
        }
        let activate =
            matches!(key, WinitKey::Named(NamedKey::Enter | NamedKey::Space)) || typed == Some(" ");
        if activate {
            return Some(self.setup_act(focus));
        }
        // Any other key is the tab's to place: it gives the keyboard back
        // to the conversation.
        None
    }

    // ---------------------------------------------------- accessibility

    /// A sentence of the setup, by its key.
    fn setup_line(&self, key: Key) -> Option<String> {
        if key == GREETING {
            let name = self.setup_name();
            Some(fill(
                t(self.lang, Words::BotsSetupGreeting),
                &[name.as_str()],
            ))
        } else if key == ROLE_STATUS {
            Some(self.setup_role_status()?.0)
        } else {
            None
        }
    }

    /// **The setup for the accessibility tree**: a group named *Set up
    /// {name}* holding the greeting, the text area with its text, and every
    /// sentence and control, in the keyboard's order. Nothing while it does
    /// not show.
    pub(super) fn setup_controls(&self) -> Vec<Control> {
        self.setup_frame(|frame| {
            let label = |name: &Option<koru_draw::el::Name>| match name {
                Some(koru_draw::el::Name::Key(words)) => t(self.lang, *words).to_owned(),
                Some(koru_draw::el::Name::Text(content)) => content.clone(),
                None => String::new(),
            };
            // Each published node, and the published node it nests under.
            let mut arena: Vec<(Control, Option<usize>)> = Vec::new();
            let mut published: Vec<Option<usize>> = vec![None; frame.nodes.len()];
            for (index, node) in frame.nodes.iter().enumerate() {
                let Some(key) = node.key else {
                    continue;
                };
                let (role, words) = match node.role {
                    Some(Role::Button) => (ControlRole::Button, label(&node.label)),
                    Some(Role::Group) => (ControlRole::Group, label(&node.label)),
                    Some(Role::List) => (ControlRole::List, label(&node.label)),
                    Some(Role::ListItem) => (ControlRole::ListItem, label(&node.label)),
                    Some(Role::TextInput) => (ControlRole::TextInput, label(&node.label)),
                    _ if node.lines().is_some() => match self.setup_line(key) {
                        Some(words) => (ControlRole::Label, words),
                        None => continue,
                    },
                    _ => continue,
                };
                let mut parent = node.parent;
                let mut nests = None;
                while let Some(at) = parent {
                    if let Some(slot) = published[at] {
                        nests = Some(slot);
                        break;
                    }
                    parent = frame.nodes[at].parent;
                }
                published[index] = Some(arena.len());
                arena.push((
                    Control {
                        key,
                        rect: node.rect,
                        role,
                        label: words,
                        value: (key == ROLE_FIELD).then(|| self.card.setup.text().to_owned()),
                        selected: node.selected,
                        disabled: node.disabled,
                        focused: self.focus == Some(key),
                        children: Vec::new(),
                    },
                    nests,
                ));
            }
            // Nest back to front, so a child is complete before it moves.
            let parents: Vec<Option<usize>> = arena.iter().map(|(_, parent)| *parent).collect();
            let mut built: Vec<Option<Control>> = arena
                .into_iter()
                .map(|(control, _)| Some(control))
                .collect();
            let mut roots = Vec::new();
            for index in (0..built.len()).rev() {
                let control = built[index].take().expect("each once");
                match parents[index] {
                    Some(parent) => built[parent]
                        .as_mut()
                        .expect("a parent precedes its children")
                        .children
                        .insert(0, control),
                    None => roots.insert(0, control),
                }
            }
            roots
        })
        .unwrap_or_default()
    }

    /// **What an assistive technology asked of one of the setup's
    /// controls.** `None` when `key` is not the setup's.
    pub(super) fn setup_accessibility_action(&mut self, key: Key, click: bool) -> Option<bool> {
        if !is_setup_key(key) {
            return None;
        }
        // An inert or absent control is inert to an assistive technology
        // too, as it is to the pointer.
        let live = self
            .setup_frame(|frame| frame.node(key).is_some_and(|node| !node.disabled))
            .unwrap_or(false);
        if !live {
            return Some(false);
        }
        if !click || key == ROLE_FIELD {
            self.focus = Some(key);
            self.card.reveal.set(true);
            return Some(true);
        }
        Some(self.setup_act(key))
    }

    /// **A client set the role's text**, as typing it would. `None` when
    /// `key` is not that field.
    pub(super) fn setup_set_value(&mut self, key: Key, text: &str) -> Option<bool> {
        if key != ROLE_FIELD {
            return None;
        }
        if !self
            .setup_frame(|frame| frame.contains(ROLE_FIELD))
            .unwrap_or(false)
        {
            return Some(false);
        }
        self.setup_fill(text);
        Some(true)
    }
}
