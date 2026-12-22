// SPDX-License-Identifier: MPL-2.0
use super::*;

fn hint(key: &'static str) -> El {
    let label = koru_keys::show_hint(koru_keys::Hinted::Literal(key), koru_keys::Section::Menu)
        .unwrap_or_default();
    row("Key hint")
        .items_center()
        .bg(Surface::Chip)
        .radius(Radius::S)
        .pad_x(Space::S1_5)
        .pad_y(Space::S0_5)
        .child(text(label).role(roles::HINT).ink(Ink::Secondary))
}
fn button(e: El, id: Id, label: String) -> El {
    e.id(id)
        .semantics(Role::Button)
        .name_text(label)
        .focusable()
        .hit()
        .action(el::Action::Click)
}
fn group(label: Words) -> El {
    row("Search group")
        .h(GROUP)
        .items_center()
        .pad_x(Space::S3)
        .child(
            text(t(crate::format::lang(), label))
                .role(roles::HINT)
                .ink(Ink::Secondary)
                .truncate(),
        )
}

impl Search {
    fn result(&self, hit: &Hit, roster: &BotsRoster, width: f32) -> El {
        let key = hit.target.key();
        let active = self.selected == Some(key);
        let mark = match hit.target {
            Target::Bot(id) => roster.row(id).map(|bot| {
                leaf("Bot face", FaceLeaf::still(bot.avatar, &bot.name, AVATAR)).decorative()
            }),
            Target::Room(id) => roster
                .listed_room(id)
                .and_then(|r| RoomAvatar::new(r, 24))
                .map(|a| leaf("Room faces", a).decorative()),
            _ => None,
        }
        .unwrap_or_else(|| {
            icon(
                if hit.routine {
                    icons::CLOCK_COUNTDOWN
                } else {
                    icons::CHAT_CIRCLE
                },
                IconSize::L,
            )
            .decorative()
            .ink(Ink::Secondary)
        });
        let mut parts = vec![row("Result icon").w(AVATAR).items_center().children([
            spacer(),
            mark,
            spacer(),
        ])];
        let available = (width - 116.).max(1.);
        let source = !hit.source.is_empty() && width >= 280.;
        parts.push(
            text(&hit.title)
                .role(roles::ROW)
                .truncate()
                .max_w(Length::Runtime(
                    if source { available * 0.61 } else { available },
                    "Search title",
                )),
        );
        if source {
            parts.push(
                text(&hit.source)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate()
                    .max_w(Length::Runtime(available * 0.35, "Search source")),
            );
        }
        parts.push(spacer());
        let mut label = hit.title.clone();
        if !hit.source.is_empty() {
            label.push_str(" · ");
            label.push_str(&hit.source);
        }
        if hit.unread {
            parts.push(roster.unread_mark());
            label.push_str(" · ");
            label.push_str(t(crate::format::lang(), Words::ChatsStatusUnread));
        }
        if active {
            parts.push(
                icon(icons::KEY_RETURN, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary),
            );
        }
        let mut result = button(
            row("Search result")
                .h(ROW)
                .items_center()
                .pad_x(Space::S3)
                .gap(Space::S3)
                .radius(Radius::M)
                .children(parts),
            key,
            label,
        )
        .selected(active);
        if active {
            result = result.bg(Surface::Selected);
        }
        result
    }

    fn tree(&self, roster: &BotsRoster, width: f32) -> El {
        let lang = crate::format::lang();
        let label = t(lang, Words::BotChatSearch);
        let mut header = row("Search field")
            .items_center()
            .h(HEADER)
            .pad_x(Space::S4)
            .gap(Space::S2)
            .child(
                icon(icons::SEARCH, IconSize::M)
                    .decorative()
                    .ink(Ink::Secondary),
            )
            .child(
                leaf(
                    "Search Bots and chats",
                    TextInputLeaf {
                        input: self.input.clone(),
                        style: InputStyle::bare(theme::role::ui()),
                        focused: true,
                        placeholder: label.into(),
                        height: 32.,
                    },
                )
                .semantic()
                .id(FIELD)
                .hit()
                .focusable()
                .semantics(Role::TextInput)
                .name_text(label.to_owned())
                .fill(),
            );
        if !self.input.borrow().is_empty() {
            header = header.child(button(
                row("Clear query").pad(Space::S1).child(
                    icon(icons::CLEAR, IconSize::M)
                        .decorative()
                        .ink(Ink::Secondary),
                ),
                CLEAR,
                t(lang, Words::LchClear).into(),
            ));
        }
        header = header.child(button(
            hint("Esc"),
            CLOSE,
            t(lang, Words::ViewerClose).into(),
        ));
        let mut list = col("Search results").pad(Space::S2);
        let mut last = None;
        for h in &self.hits {
            let bot = matches!(h.target, Target::Bot(_));
            if last != Some(bot) {
                let label = if bot {
                    Words::BotsTitle
                } else if self.input.borrow().raw_text().trim().is_empty() {
                    Words::BotRecentChats
                } else {
                    Words::ChatsTitle
                };
                list = list.child(group(label));
                last = Some(bot);
            }
            list = list.child(self.result(h, roster, width));
        }
        if self.reader.failed {
            list = list.child(group(Words::BotsUnavailable));
        } else if self.reader.reading() && self.hits.is_empty() {
            list = list.child(group(Words::BotsLoading));
        } else if self.hits.is_empty() {
            list = list.child(group(Words::AiFindNone));
        }
        let footer = row("Search shortcuts")
            .items_center()
            .h(FOOTER)
            .gap(Space::S1_5)
            .pad_x(Space::S4)
            .children([
                hint("↑"),
                hint("↓"),
                text(t(lang, Words::BotSearchNavigate))
                    .role(roles::HINT)
                    .ink(Ink::Secondary)
                    .truncate(),
                hint("Enter"),
                text(t(lang, Words::BotSearchOpen))
                    .role(roles::HINT)
                    .ink(Ink::Secondary)
                    .truncate(),
            ]);
        col("Bot search dialog").id(ROOT).children([
            header,
            divider(Line::Divider),
            scroll_y("Search matches")
                .id(BODY)
                .fill()
                .offset(self.scroll)
                .scrollbar()
                .child(list),
            divider(Line::Divider),
            footer,
        ])
    }

    pub(in super::super) fn draw(
        &mut self,
        roster: &BotsRoster,
        engine: &mut TextEngine,
        canvas: &mut Scene,
        root: Affine,
        viewport: (f32, f32),
    ) {
        let bounds = koru_search_ui::SearchModal::new(viewport).bounds();
        let w = 554_f32.min(bounds.w);
        // Keep the input, result viewport and keyboard hints in place as
        // asynchronous matches arrive or disappear.
        let h = (viewport.1 - bounds.y - 16.).clamp(1., 560.);
        let rect = Rect::new((viewport.0 - w) * 0.5, bounds.y, w, h);
        let mut tree = self.tree(roster, w);
        let mut frame = tree.layout(engine, &mut self.cache, rect, el::FrameCx::root());
        if self.reveal
            && let Some(id) = self.selected
            && let Some((_, offset)) = frame.reveal(id)
            && offset != self.scroll
        {
            self.scroll = offset;
            tree = self.tree(roster, w);
            frame = tree.layout(engine, &mut self.cache, rect, el::FrameCx::root());
        }
        self.reveal = false;
        if let Some(node) = frame.node(BODY)
            && let Some((content, offset)) = node.scroll
        {
            self.scroll = offset;
            self.more = content - offset - node.rect.h < ROW.value * 3.;
        }
        koru_ui::modal::draw(canvas, root, viewport, |canvas| {
            let _panel = scene::floating_panel_scope(
                canvas,
                root,
                rect.x,
                rect.y,
                w,
                h,
                &scene::Panel::popover(Radius::XL.px(Profile::Desktop, w, h)),
            );
            frame.paint(&tree, canvas, root, engine);
        });
        self.frame = Some(frame);
    }
}
