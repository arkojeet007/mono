// SPDX-License-Identifier: MPL-2.0
//! One importance choice. The host supplies radio selection, identity,
//! focus and activation. A compact card uses the same symbol and title.
use koru_ai_core::bots::queue::Level;
use koru_draw::{
    el::{El, col, row, text},
    theme::{Ink, Radius, Space, Surface, roles},
};
use koru_i18n::{Key::*, Lang, t};

pub const LEVELS: [Level; 3] = [Level::High, Level::Normal, Level::Low];

pub fn label(lang: Lang, level: Level) -> String {
    let (symbol, key) = match level {
        Level::High => ("⇈", ImportanceHigh),
        Level::Normal => ("=", ImportanceNormal),
        Level::Low => ("⇊", ImportanceLow),
    };
    let name = t(lang, key);
    if lang.is_rtl() {
        format!("{name} {symbol}")
    } else {
        format!("{symbol} {name}")
    }
}

pub fn option(
    lang: Lang,
    level: Level,
    selected: bool,
    focused: bool,
    hot: bool,
    compact: bool,
) -> (El, String) {
    let mut name = label(lang, level);
    let mut body = col("Importance text")
        .gap(Space::S0_5)
        .fill()
        .child(text(name.clone()).role(roles::POPOVER_HEADING).wrap());
    if !compact {
        let caption = t(
            lang,
            match level {
                Level::High => ImportanceFirst,
                Level::Normal => ImportanceMiddle,
                Level::Low => ImportanceLast,
            },
        );
        body = body.child(text(caption).role(roles::META).wrap().ink(Ink::Secondary));
        name.push(' ');
        name.push_str(caption);
    }
    let mut children = vec![body, text(if selected { "◉" } else { "○" }).role(roles::UI)];
    if lang.is_rtl() {
        children.reverse();
    }
    let el = row("Importance option")
        .items_center()
        .gap(Space::S2)
        .pad(Space::S3)
        .radius(Radius::M)
        .selected(selected)
        .bg(if focused {
            Surface::Selected
        } else if hot || selected {
            Surface::Hover
        } else {
            Surface::Raised
        })
        .children(children);
    (el, name)
}
