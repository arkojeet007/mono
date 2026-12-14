// SPDX-License-Identifier: MPL-2.0
//! Keep the measured tree and its input geometry together. A status-only
//! refresh returns the same Arc, so it needs no layout or text shaping.
use super::*;
use koru_draw::{el::El, theme};
use koru_i18n::Lang;
use std::sync::{Arc, Weak};

#[derive(PartialEq)]
struct Style {
    lang: Lang,
    viewport: (f32, f32),
    interaction: Interaction,
    contrast: theme::Contrast,
    profile: theme::tokens::Profile,
    font: theme::FontChoice,
    density: theme::Density,
    palette: usize,
    selected: [Option<u64>; 3],
    sort: MetricsSort,
    descending: bool,
    scroll: f32,
    expanded: state::ToolExpansion,
}
pub(super) struct Cached {
    style: Style,
    data: Weak<state::Data>,
    frame: Rc<Frame>,
    tree: El,
    actions: Vec<Action>,
    segments: Vec<Rect>,
}
impl MetricsView {
    pub(super) fn paint_report(&mut self, scene: &mut Scene, root: Affine, lang: Lang) {
        let interaction = Interaction {
            hot: self.hot.map(Action::id),
            pressed: None,
            focused: self.focus.map(Action::id),
        };
        let cx = FrameCx::root().with_interaction(interaction);
        let i = self.state.index();
        let mut style = Style {
            lang,
            viewport: self.viewport,
            interaction,
            contrast: cx.contrast,
            profile: cx.profile,
            font: theme::ui_font(),
            density: theme::density(),
            palette: theme::p() as *const _ as usize,
            selected: self.state.selected,
            sort: self.state.sort,
            descending: self.state.descending,
            scroll: self.scroll,
            expanded: self.state.expanded.clone(),
        };
        let cacheable = self
            .state
            .data
            .as_ref()
            .filter(|_| self.state.preview.is_none());
        if let (Some(data), Some(hit)) = (cacheable, &self.layouts[i])
            && hit.style == style
            && hit.data.as_ptr() == Arc::as_ptr(data)
        {
            if !self
                .frame
                .as_ref()
                .is_some_and(|f| Rc::ptr_eq(f, &hit.frame))
            {
                self.actions.clone_from(&hit.actions);
                self.segments.clone_from(&hit.segments);
                self.frame = Some(hit.frame.clone());
            }
            hit.frame.paint(&hit.tree, scene, root, &mut self.engine);
            return;
        }
        self.actions.clear();
        self.segments.clear();
        let (tree, labels) = view::tree(
            &self.state,
            &mut self.engine,
            &mut self.actions,
            lang,
            self.viewport.0,
            if self.state.data.is_some() {
                self.scroll
            } else {
                0.
            },
            interaction,
        );
        let frame = Rc::new(tree.layout(
            &mut self.engine,
            &mut self.cache,
            Rect::new(0., 0., self.viewport.0, self.viewport.1),
            cx,
        ));
        if let Some(node) = frame.node(RANGE) {
            self.segments = koru_ui::segmented::Segmented::layout_in(
                &mut self.engine,
                &labels.each_ref().map(String::as_str),
                node.rect,
            )
            .segments;
        }
        frame.paint(&tree, scene, root, &mut self.engine);
        if let Some(data) = cacheable {
            if let Some((_, offset)) = frame.node(LIST).and_then(|n| n.scroll) {
                self.scroll = offset;
                style.scroll = offset;
            }
            self.layouts[i] = Some(Cached {
                style,
                data: Arc::downgrade(data),
                frame: frame.clone(),
                tree,
                actions: self.actions.clone(),
                segments: self.segments.clone(),
            });
        }
        self.frame = Some(frame);
    }
}
