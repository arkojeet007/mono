// SPDX-License-Identifier: MPL-2.0
//! The latest painted frame owns the hit boxes and published controls.
//! A changed set of choices retires that frame and its accessibility ids.
use super::*;
use crate::bots::{
    faces::FaceLeaf,
    view::{
        controls::{ButtonLeaf, DropdownLeaf, IconLeaf},
        region::focus_order,
    },
};
use accesskit::{Action as Native, ActionData, Role as NativeRole};
use koru_chats_ui::inbox::ChatRow;
use koru_draw::{
    el::{leaf, spacer},
    scene,
    theme::{Metric, Profile},
};
use koru_ui::{button::ActionStyle, el_leaves::TextInputLeaf, text_input::InputStyle};
use koru_workspace_host::accessibility::{
    ControlPart, Occurrence, Revision, SemanticNode, ViewSlot, WindowSlot,
};
use koru_workspace_host::{ImeTarget, ImeTargetId};
use winit::{
    event::Ime,
    keyboard::{Key as Input, ModifiersState, NamedKey},
    window::CursorIcon,
};

const HEADER: Key = Key::surface(ROOM, "header");
const FOOTER: Key = Key::surface(ROOM, "footer");
const WIDTH: Metric = Metric::new("ROOM_DIALOG_WIDTH", 520.);
const FACE: Metric = Metric::new("ROOM_BOT_FACE", 32.);

impl RoomForm {
    fn field(&self, key: Key, input: Rc<RefCell<TextInput>>, name: Words) -> El {
        let focused = self.focus == key && !self.locked();
        let label = t(self.lang, name);
        leaf(
            "Room field",
            TextInputLeaf {
                input,
                style: InputStyle::form(focused),
                focused,
                placeholder: label.into(),
                height: metrics::BUTTON_MIN.value,
            },
        )
        .semantic()
        .id(key)
        .hit()
        .focusable()
        .disabled(self.locked())
        .action(Action::Click)
        .action(Action::Focus)
        .semantics(Role::TextInput)
        .name_text(label.to_owned())
    }

    fn sentence(&self, key: Key, words: Words) -> El {
        text(t(self.lang, words))
            .named("Room guidance")
            .role(roles::META)
            .ink(Ink::Secondary)
            .wrap()
            .id(key)
            .semantics(Role::Group)
            .name(words)
    }

    fn status(&self) -> Option<Words> {
        if self.busy() {
            Some(Words::RoomCreating)
        } else if self.unavailable {
            Some(Words::RoomUnavailable)
        } else if self.topic.borrow().raw_text().chars().count() > 256 {
            Some(Words::RoomTitleLimit)
        } else {
            self.error
        }
    }

    fn bot_row(&self, bot: &Choice) -> El {
        let selected = if self.choosing_lead {
            self.lead == Some(bot.id)
        } else {
            self.selected.contains(&bot.id)
        };
        let disabled =
            self.locked() || !self.choosing_lead && !selected && self.selected.len() >= 8;
        let preview = if self.lead == Some(bot.id) {
            t(self.lang, Words::RoomPaneLead)
        } else {
            ""
        };
        let label = if preview.is_empty() {
            bot.name.clone()
        } else {
            format!("{} · {preview}", bot.name)
        };
        ChatRow {
            key: bot.key(self.choosing_lead),
            kind: bot.kind,
            name: &bot.name,
            preview: preview.to_owned(),
            label,
            selected,
            stale: disabled,
            rtl: self.lang.is_rtl(),
        }
        .element(
            leaf("Room Bot", FaceLeaf::still(bot.avatar, &bot.name, FACE)).decorative(),
            [icon(
                if selected {
                    icons::CHECK_SQUARE
                } else {
                    icons::SQUARE
                },
                IconSize::M,
            )
            .decorative()
            .ink(if selected {
                Ink::Accent
            } else {
                Ink::Secondary
            })],
        )
        .disabled(disabled)
    }

    fn lead(&self) -> El {
        let label = self
            .choices
            .iter()
            .find(|b| Some(b.id) == self.lead)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| t(self.lang, Words::RoomPaneChoose).to_owned());
        let caption = format!("{} · {label}", t(self.lang, Words::RoomPaneLead));
        let pick = leaf(
            "Room lead",
            DropdownLeaf {
                label,
                width: metrics::BUTTON_MIN.value,
                open: self.choosing_lead,
                focused: self.focus == LEAD,
            },
        )
        .semantic()
        .id(LEAD)
        .hit()
        .focusable()
        .disabled(self.locked() || self.selected.is_empty())
        .semantics(Role::Button)
        .name_text(caption)
        .action(Action::Click)
        .action(Action::Focus);
        col("Who answers first")
            .gap(Space::S1)
            .child(
                text(t(self.lang, Words::RoomPaneLead))
                    .role(roles::ROW)
                    .wrap(),
            )
            .child(pick)
            .child(self.sentence(Key::surface(ROOM, "routing"), Words::RoomFirst))
    }

    fn tree(&self, engine: &mut TextEngine) -> El {
        let rtl = self.lang.is_rtl();
        let close = leaf(
            "Close room form",
            IconLeaf {
                glyph: icons::WINDOW_CLOSE,
                disabled: false,
            },
        )
        .semantic()
        .id(CLOSE)
        .hit()
        .focusable()
        .semantics(Role::Button)
        .name(Words::ViewerClose)
        .action(Action::Click)
        .action(Action::Focus)
        .states(&BOT_ROW_STATES);
        let heading = if self.choosing_lead {
            Words::RoomPaneChoose
        } else {
            Words::RoomNew
        };
        let title = text(t(self.lang, heading))
            .named("Room heading")
            .role(roles::POPOVER_HEADING)
            .fill()
            .emphasis(true)
            .truncate();
        let header = row("Room header")
            .id(HEADER)
            .pad(Space::S3)
            .items_center()
            .children(if rtl { [close, title] } else { [title, close] });
        let mut content = col("Room details")
            .gap(Space::S2)
            .pad_x(Space::S4)
            .pad_y(Space::S1);
        if self.choosing_lead {
            content = content.child(self.lead());
        } else {
            content = content
                .child(text(t(self.lang, Words::RoomTopic)).role(roles::ROW).wrap())
                .child(self.field(TITLE, self.topic.clone(), Words::RoomTopic))
                .child(text(t(self.lang, Words::RoomWho)).role(roles::ROW).wrap())
                .child(self.sentence(Key::surface(ROOM, "limit"), Words::RoomLimit))
                .child(self.field(SEARCH, self.search.clone(), Words::RoomFind));
        }
        let mut choices = self.visible().peekable();
        if choices.peek().is_none() {
            content = content.child(self.sentence(
                Key::surface(ROOM, "empty"),
                if self.choices.is_empty() {
                    Words::RoomPaneNoBots
                } else {
                    Words::RoomNoMatch
                },
            ));
        }
        content = content.child(col("Room choices").children(choices.map(|b| self.bot_row(b))));
        if !self.choosing_lead {
            content = content
                .child(self.lead())
                .child(self.sentence(Key::surface(ROOM, "shared"), Words::RoomShared));
        }
        let mut button = |key: Key, words: Words, style, disabled| {
            leaf(
                "Room action",
                ButtonLeaf::new(
                    engine,
                    t(self.lang, words).into(),
                    style,
                    disabled,
                    self.focus == key,
                ),
            )
            .semantic()
            .id(key)
            .hit()
            .focusable()
            .disabled(disabled)
            .semantics(Role::Button)
            .name(words)
            .action(Action::Click)
            .action(Action::Focus)
        };
        let mut buttons = vec![
            spacer(),
            button(
                CANCEL,
                if self.choosing_lead {
                    Words::Back
                } else if self.held() {
                    Words::ViewerClose
                } else {
                    Words::BotsDialogCancel
                },
                ActionStyle::Secondary,
                false,
            ),
        ];
        if !self.choosing_lead && !self.unavailable {
            buttons.push(button(
                CREATE,
                if self.retry.is_some() && !self.busy() {
                    Words::BotsRetry
                } else {
                    Words::RoomCreate
                },
                ActionStyle::Primary,
                !self.can_create(),
            ));
        }
        if rtl {
            buttons.reverse();
        }
        let mut footer = col("Room footer").id(FOOTER).pad(Space::S3).gap(Space::S2);
        if let Some(key) = self.status() {
            footer = footer.child(self.sentence(NOTICE, key));
        }
        col("New room dialog")
            .id(ROOT)
            .semantics(Role::Group)
            .name(Words::RoomNew)
            .child(header)
            .child(
                scroll_y("Room form")
                    .id(BODY)
                    .fill()
                    .offset(self.scroll)
                    .scrollbar()
                    .child(content),
            )
            .child(
                footer.child(
                    row("Room actions")
                        .items_center()
                        .gap(Space::S2)
                        .children(buttons),
                ),
            )
    }

    fn layout(&mut self, engine: &mut TextEngine, viewport: (f32, f32)) -> (El, Frame, Rect) {
        let margin = Space::S3.px(Profile::Desktop);
        let w = WIDTH.value.min((viewport.0 - 2. * margin).max(0.));
        let mut tree = self.tree(engine);
        let cx = FrameCx::root().with_interaction(Interaction {
            hot: self.hot,
            pressed: None,
            focused: Some(self.focus),
        });
        let probe = tree.layout(
            engine,
            &mut self.cache,
            Rect::new(0., 0., w, viewport.1),
            cx,
        );
        let h = (probe.node(HEADER).unwrap().rect.h
            + probe.node(FOOTER).unwrap().rect.h
            + probe.node(BODY).and_then(|b| b.scroll).map_or(0., |s| s.0))
        .min((viewport.1 - 2. * margin).max(0.));
        let rect = Rect::new((viewport.0 - w) * 0.5, (viewport.1 - h) * 0.5, w, h);
        let mut frame = tree.layout(engine, &mut self.cache, rect, cx);
        if self.reveal
            && let Some((_, offset)) = frame.reveal(self.focus)
            && self.scroll != offset
        {
            self.scroll = offset;
            tree = self.tree(engine);
            frame = tree.layout(engine, &mut self.cache, rect, cx);
        }
        self.reveal = false;
        self.scroll = frame.node(BODY).and_then(|n| n.scroll).map_or(0., |s| s.1);
        (tree, frame, rect)
    }

    pub(crate) fn draw(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) {
        let (tree, frame, r) = self.layout(engine, viewport);
        let radius = Radius::XL.px(Profile::Desktop, r.w, r.h);
        koru_ui::modal::draw(canvas, root, viewport, |canvas| {
            let _panel = scene::floating_panel_scope(
                canvas,
                root,
                r.x,
                r.y,
                r.w,
                r.h,
                &scene::Panel::popover(radius),
            );
            frame.paint(&tree, canvas, root, engine);
        });
        self.frame = Some(frame);
    }

    fn input(&self) -> Option<Rc<RefCell<TextInput>>> {
        if self.locked() || self.choosing_lead {
            return None;
        }
        match self.focus {
            TITLE => Some(self.topic.clone()),
            SEARCH => Some(self.search.clone()),
            _ => None,
        }
    }

    fn focus(&mut self, key: Key) {
        if self.focus != key
            && let Some(input) = self.input()
        {
            crate::input_engine::with(|e| input.borrow_mut().blur(e));
        }
        self.focus = key;
        self.reveal = true;
    }

    fn changed(&mut self) {
        // A delayed submit belongs to the text the person saw. IME
        // identity stays stable for the lifetime of the current field.
        self.visit = Uuid::new_v4();
        self.error = None;
        if self.focus == SEARCH {
            self.scroll = 0.;
        }
        self.frame = None;
        self.reveal = true;
    }

    pub(crate) fn ime_target(&self) -> Option<ImeTarget> {
        let input = self.input()?;
        let owner = self.ime_owner;
        let rect = self
            .frame
            .as_ref()
            .and_then(|f| f.node(self.focus))
            .map(|n| n.rect);
        Some(ImeTarget {
            id: ImeTargetId {
                owner,
                control: u64::from(self.focus == SEARCH),
            },
            cursor_area: rect.and_then(|rect| input.borrow().ime_cursor_area(rect).or(Some(rect))),
        })
    }

    pub(crate) fn ime(
        &mut self,
        engine: &mut TextEngine,
        target: ImeTargetId,
        event: &Ime,
    ) -> bool {
        if self.ime_target().is_none_or(|t| t.id != target) {
            return false;
        }
        let Some(input) = self.input() else {
            return false;
        };
        let changed = input.borrow_mut().ime(engine, event);
        if changed {
            self.changed();
        }
        changed
    }

    pub(crate) fn key(
        &mut self,
        engine: &mut TextEngine,
        key: &Input,
        typed: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        match key {
            Input::Named(NamedKey::Escape) => {
                if let Some(input) = self.input()
                    && input.borrow().is_composing()
                {
                    input.borrow_mut().ime_cancel(engine);
                } else if self.choosing_lead {
                    self.activate(LEAD);
                } else {
                    self.activate(CLOSE);
                }
            }
            Input::Named(NamedKey::Tab | NamedKey::ArrowDown | NamedKey::ArrowUp) => {
                let order = match &self.frame {
                    Some(frame) => focus_order(frame),
                    None => focus_order(&self.layout(engine, (WIDTH.value, WIDTH.value)).1),
                };
                let backwards = mods.shift_key() || *key == Input::Named(NamedKey::ArrowUp);
                let mut iter = order.into_iter();
                let next = if backwards {
                    step(iter.rev(), self.focus)
                } else {
                    step(&mut iter, self.focus)
                };
                if let Some(to) = next {
                    self.focus(to);
                }
            }
            Input::Named(NamedKey::Enter) if self.focus == TITLE || self.focus == SEARCH => {
                if self.focus == TITLE {
                    self.focus(SEARCH);
                } else {
                    let first = self
                        .visible()
                        .find(|b| self.selected.len() < 8 || self.selected.contains(&b.id))
                        .map(|b| b.key(false));
                    if let Some(k) = first {
                        self.focus(k);
                    }
                }
            }
            Input::Named(NamedKey::Enter | NamedKey::Space) if self.input().is_none() => {
                self.activate(self.focus);
            }
            _ => {
                if let Some(input) = self.input() {
                    let before = input.borrow().value();
                    input.borrow_mut().key(engine, key, typed, mods);
                    if input.borrow().raw_text() != before {
                        self.changed();
                    }
                }
            }
        }
        true
    }

    pub(crate) fn press(&mut self, engine: &mut TextEngine, x: f32, y: f32) -> bool {
        let Some(frame) = &self.frame else {
            return true;
        };
        if let Some(bar) = frame.scrollbar(BODY).filter(|b| b.in_gutter(x, y)) {
            let grab = bar.grab_at(x, y);
            self.thumb = Some(grab);
            if let Some(offset) = frame.drag_offset(BODY, y, grab) {
                self.scroll = offset;
            }
            return true;
        }
        if let Some(key) = frame.hit_at(x, y)
            && let Some(node) = frame.node(key)
            && !node.disabled
        {
            let rect = node.rect;
            self.focus(key);
            if let Some(input) = self.input() {
                input.borrow_mut().click(engine, rect, x, y);
            } else {
                self.activate(key);
            }
        }
        true
    }

    pub(crate) fn hover(&mut self, engine: &mut TextEngine, x: f32, y: f32) -> bool {
        let Some(frame) = &self.frame else {
            return false;
        };
        if let Some(grab) = self.thumb
            && let Some(offset) = frame.drag_offset(BODY, y, grab)
        {
            self.scroll = offset;
            return true;
        }
        if let Some(input) = self.input()
            && input.borrow().is_dragging()
            && let Some(rect) = frame.node(self.focus).map(|n| n.rect)
        {
            return input.borrow_mut().drag(engine, rect, x);
        }
        let hot = frame.hit_at(x, y);
        std::mem::replace(&mut self.hot, hot) != hot
    }

    pub(crate) fn release(&mut self) -> bool {
        self.thumb = None;
        if let Some(input) = self.input() {
            input.borrow_mut().release();
        }
        true
    }

    pub(crate) fn scroll(&mut self, dy: f32) -> bool {
        self.scroll = (self.scroll + dy).max(0.);
        self.reveal = false;
        true
    }

    pub(crate) fn cursor(&self, x: f32, y: f32) -> CursorIcon {
        match self.frame.as_ref().and_then(|frame| frame.hit_at(x, y)) {
            Some(TITLE | SEARCH) if !self.locked() => CursorIcon::Text,
            _ => CursorIcon::Default,
        }
    }

    fn occurrence(&self, window: WindowSlot, view: ViewSlot, key: Key) -> Occurrence {
        let mut id = Revision::new();
        id.uuid(self.visit);
        if let koru_draw::el::Object::Model(model) = key.object {
            id.uuid(Uuid::from_u128(model));
        }
        Occurrence::instance(window, view, ROOM, id.finish(), ControlPart::new(key.part))
    }
    pub(crate) fn focused(&self, window: WindowSlot, view: ViewSlot) -> Occurrence {
        self.occurrence(window, view, self.focus)
    }
    pub(crate) fn revise(&self, revision: &mut Revision) {
        revision
            .uuid(self.visit)
            .str(&self.topic.borrow().value())
            .str(&self.search.borrow().value())
            .str(self.focus.part)
            .f32(self.scroll)
            .bool(self.frame.is_some());
        if let koru_draw::el::Object::Model(model) = self.focus.object {
            revision.uuid(Uuid::from_u128(model));
        }
    }
    pub(crate) fn semantics(&self, window: WindowSlot, view: ViewSlot) -> Option<SemanticNode> {
        let frame = self.frame.as_ref()?;
        let mut nodes = Vec::new();
        for n in &frame.nodes {
            let (Some(key), Some(role)) = (n.key, n.role) else {
                continue;
            };
            if key == ROOT {
                continue;
            }
            let label = match &n.label {
                Some(koru_draw::el::Name::Text(s)) => s.clone(),
                Some(koru_draw::el::Name::Key(k)) => t(self.lang, *k).to_owned(),
                None => continue,
            };
            let kind = match role {
                Role::TextInput => NativeRole::TextInput,
                Role::Button | Role::ListItem => NativeRole::Button,
                _ => NativeRole::Label,
            };
            let mut node = SemanticNode::new(self.occurrence(window, view, key), kind)
                .with_label(label)
                .with_bounds(n.hit_region().unwrap_or(n.rect));
            if key == NOTICE {
                node = node.with_live(accesskit::Live::Polite);
            }
            if let Some(on) = n.selected {
                node = node.with_toggled(on);
            }
            if key == TITLE || key == SEARCH {
                node = node.with_value(if key == TITLE {
                    self.topic.borrow().value()
                } else {
                    self.search.borrow().value()
                });
                if !n.disabled {
                    node = node.with_action(Native::SetValue);
                }
            }
            if n.disabled {
                node = node.disabled(true);
            } else if n.focusable {
                node = node.with_actions([Native::Focus, Native::Click]);
            }
            nodes.push(node);
        }
        let mut root = SemanticNode::new(self.occurrence(window, view, ROOT), NativeRole::Dialog)
            .with_label(t(
                self.lang,
                if self.choosing_lead {
                    Words::RoomPaneChoose
                } else {
                    Words::RoomNew
                },
            ))
            .with_bounds(frame.node(ROOT)?.rect)
            .modal()
            .with_children(nodes);
        if self.busy() {
            root = root.with_busy();
        }
        Some(root)
    }

    fn target_key(&self, target: Occurrence) -> Option<Key> {
        self.frame.as_ref()?.nodes.iter().find_map(|node| {
            let key = node.key?;
            (node.focusable
                && !node.disabled
                && self.occurrence(target.window, target.view, key) == target)
                .then_some(key)
        })
    }

    pub(crate) fn is_target(&self, target: Occurrence) -> bool {
        self.target_key(target).is_some()
    }

    pub(crate) fn action(
        &mut self,
        engine: &mut TextEngine,
        target: Occurrence,
        action: Native,
        data: Option<&ActionData>,
    ) -> bool {
        let Some(key) = self.target_key(target) else {
            return false;
        };
        match (action, data) {
            (Native::Focus, _) => {
                self.focus(key);
                true
            }
            (Native::Click, _) => {
                self.focus(key);
                self.input().is_some() || self.activate(key)
            }
            (Native::SetValue, Some(ActionData::Value(s))) if key == TITLE || key == SEARCH => {
                self.focus(key);
                let Some(input) = self.input() else {
                    return false;
                };
                input.borrow_mut().set_text(engine, s);
                self.changed();
                true
            }
            _ => false,
        }
    }
}

fn step(mut keys: impl Iterator<Item = Key>, focus: Key) -> Option<Key> {
    let first = keys.next()?;
    if first != focus {
        keys.find(|k| *k == focus);
    }
    keys.next().or(Some(first))
}
