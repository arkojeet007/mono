// SPDX-License-Identifier: MPL-2.0
//! FC72. The queue supplies display text and the precise opening key.
//! No service, session, draft body or navigation state crosses this boundary.
use koru_draw::{
    el::{Action, El, Key, Look, Ring, Role, StateRecipe, col, row, text},
    theme::{Ink, Line, Metric, Radius, Space, Surface, roles},
};

static STATES: StateRecipe = StateRecipe {
    name: "waiting row",
    base: Look::NONE,
    selected: Look::bg(Surface::Selected),
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::bg(Surface::Selected),
    selected_pressed: Look::bg(Surface::Selected),
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

static ROW_FOCUS: StateRecipe = StateRecipe {
    hover: Look::NONE,
    pressed: Look::NONE,
    ..STATES
};

/// Both targets light one plate. The menu stays a sibling button so
/// activating its key never opens the item.
pub fn waiting_row(
    key: Key,
    avatar: El,
    title: &str,
    source: &str,
    state: &str,
    rtl: bool,
    draft: bool,
    menu: Option<(Key, El)>,
) -> El {
    let details = col("Waiting item")
        .fill()
        .child(text(title).named("Item title").role(roles::UI).truncate())
        .child(
            text(source)
                .named("Source and time")
                .role(roles::META)
                .ink(Ink::Secondary)
                .truncate(),
        );
    let action = text(state)
        .named("Item state")
        .role(roles::META)
        .ink(if draft { Ink::Secondary } else { Ink::Accent })
        .truncate()
        .max_w(Metric::new("WAITING_STATE_MAX", 122.));
    let mut parts = vec![avatar, details, action];
    if rtl {
        parts.reverse();
    }
    let button = row("Waiting row")
        .id(key)
        .min_h(Metric::new("WAITING_ROW_MIN", 56.))
        .pad_x(Space::S2)
        .gap(Space::S2_5)
        .items_center()
        .radius(Radius::M)
        .states(if menu.is_some() { &ROW_FOCUS } else { &STATES })
        .hit()
        .focusable()
        .action(Action::Click)
        .action(Action::Focus)
        .semantics(Role::Button)
        .name_text(format!("{title} · {source} · {state}"))
        .children(parts);
    let Some((menu_key, more)) = menu else {
        return button;
    };
    let mut parts = vec![button.fill(), more];
    if rtl {
        parts.reverse();
    }
    row("Waiting result")
        .items_center()
        .activity([key, menu_key])
        .hit_as(key)
        .radius(Radius::M)
        .states(&STATES)
        .children(parts)
}
