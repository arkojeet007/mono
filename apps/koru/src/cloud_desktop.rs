// SPDX-License-Identifier: MPL-2.0
//! Standalone Koru window for a native RFB connection. Operators already
//! serving a desktop can still launch the previous local WebView viewer.
mod native;
pub(crate) mod preview;
mod rfb;
pub(crate) mod routes;
mod ticket;
pub(crate) mod words;
use native::{Desktop, Wake};
mod header;
use header::{Header, Hit};
use koru_draw::{text::TextEngine, theme};
use koru_ui::caption::Action;
use koru_webview::{Navigation, PhysicalRect, WebConfig, WebEvent, WebSurface};
use koru_window::{MultiWindowApp, WindowKey, WindowRequest, resize, run_windows};
use std::{
    cell::Cell,
    io::{Read, Write},
    rc::Rc,
    sync::mpsc::Receiver,
};
use vello::Scene;
use winit::{
    dpi::{LogicalSize, PhysicalSize},
    event::{ElementState, WindowEvent},
    event_loop::EventLoopProxy,
    keyboard::{Key, ModifiersState, NamedKey, PhysicalKey},
    window::{ResizeDirection, Window, WindowAttributes},
};

fn allowed(url: &str) -> bool {
    let Some((port, key)) = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.split_once("/#"))
    else {
        return false;
    };
    port.parse::<u16>()
        .is_ok_and(|n| n >= 1024 && n.to_string() == port)
        && key.len() == 43
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

// A running operator can predate this window. Keep the page's own noVNC
// actions (including focus and view-only changes) and present them once,
// in the Koru caption. Report the actual state after each action.
const CONNECT: &str = r#"(()=>{
    const button=document.getElementById("control");
    const report=()=>window.ipc.postMessage(button.textContent==="Release control"?"controlling":"watching");
    document.querySelector("header").style.display="none";
    document.querySelector("main").style.height="100vh";
    button.addEventListener("click",report);
    report();
})()"#;

#[derive(Default)]
struct Viewer {
    surface: Option<(WebSurface, Receiver<WebEvent>)>,
    url: String,
    ticket: Option<native::Ticket>,
    native_title: Option<String>,
    desktop: Option<Desktop>,
    announced: bool,
    proxy: Option<EventLoopProxy<Wake>>,
    ready: Rc<Cell<bool>>,
    controlling: Option<bool>,
    encoding: rfb::Encoding,
    header: Header,
    maximized: bool,
    fullscreen: bool,
    overlay: bool,
    fullscreen_request: Option<bool>,
    modifiers: ModifiersState,
    fullscreen_key: Option<PhysicalKey>,
    menu_keys: Vec<PhysicalKey>,
    request: Option<WindowRequest>,
    exit: bool,
}
fn bounds(size: PhysicalSize<u32>, scale: f64, maximized: bool) -> PhysicalRect {
    let px = |n: f32| (f64::from(n) * scale).round() as u32;
    let top = px(theme::CAPTION_H);
    let edge = if maximized { 0 } else { px(resize::BORDER) };
    PhysicalRect {
        x: edge as i32,
        y: top as i32,
        width: size.width.saturating_sub(2 * edge),
        height: size.height.saturating_sub(top + edge),
    }
}

impl Viewer {
    fn toggle_fullscreen(&mut self) {
        self.header.close_menu();
        if let Some(view) = &mut self.desktop {
            self.exit |= !view.release();
        }
        self.fullscreen_request = Some(!self.fullscreen);
    }

    // Resolve before sending input to RFB. Keep ownership until key up,
    // including repeats and any change of modifiers while held.
    fn local_key(
        &mut self,
        key: &Key,
        physical: PhysicalKey,
        state: ElementState,
        repeat: bool,
        synthetic: bool,
    ) -> bool {
        if let Some(i) = self.menu_keys.iter().position(|k| *k == physical) {
            if state == ElementState::Released {
                self.menu_keys.swap_remove(i);
            }
            return true;
        }
        if self.fullscreen_key == Some(physical) {
            if state == ElementState::Released {
                self.fullscreen_key = None;
            }
            return true;
        }
        if state == ElementState::Released
            || self.native_title.is_none()
            || !koru_keys::registry::get(koru_keys::ShortcutId::ToggleBotViewerFullscreen)
                .chord
                .matches(key, None, self.modifiers)
        {
            // The window dispatcher still delivers the key to our menu.
            // Consume it before the RFB and clipboard paths, including
            // any repeats or releases after Escape dismissed the menu.
            if self.header.menu_open() {
                if state.is_pressed() && !synthetic {
                    self.menu_keys.push(physical);
                }
                return true;
            }
            return false;
        }
        if !repeat && !synthetic {
            self.fullscreen_key = Some(physical);
            if self.controlling.is_some() {
                self.toggle_fullscreen();
            }
        }
        true
    }

    fn title(&self, status: &str) -> String {
        let name = self.native_title.as_deref().unwrap_or("Bot’s computer");
        format!("Koru · {name} · {status}")
    }

    fn reveal_header(&self, y: f32) -> bool {
        self.fullscreen
            && (self.header.menu_open() || y < if self.overlay { theme::CAPTION_H } else { 6. })
    }

    // Never send a local action to the remote screen beneath it. Forward
    // releases so a drag ending over the exit control cannot get stuck.
    fn local_pointer(&self, event: &WindowEvent, scale: f64) -> bool {
        if self.header.menu_open()
            && matches!(
                event,
                WindowEvent::CursorMoved { .. }
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::MouseWheel { .. }
            )
        {
            return true;
        }
        self.fullscreen
            && match event {
                WindowEvent::CursorMoved { position, .. } => {
                    let p = position.to_logical::<f32>(scale);
                    self.reveal_header(p.y)
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    ..
                }
                | WindowEvent::MouseWheel { .. } => self.overlay,
                _ => false,
            }
    }

    fn set_encoding(&mut self, next: rfb::Encoding) -> bool {
        let Some(control) = self.controlling else {
            return false;
        };
        if self.encoding == next
            || self
                .desktop
                .as_ref()
                .is_some_and(|v| !v.set_encoding(control, next))
        {
            return false;
        }
        self.encoding = next;
        true
    }

    fn open(&mut self, parent: &Window) -> bool {
        let url = self.url.clone();
        let config = WebConfig {
            url: url.clone(),
            data_directory: std::env::temp_dir().join("KoruViewer"),
            policy: Box::new(move |target| {
                if target == url {
                    Navigation::Allow
                } else {
                    Navigation::Refuse
                }
            }),
            devtools: false,
            user_agent_suffix: None,
        };

        let Some(proxy) = self.proxy.take() else {
            return false;
        };
        let wake = move || {
            let _ = proxy.send_event(Wake::Web);
        };
        let rect = bounds(parent.inner_size(), parent.scale_factor(), self.maximized);
        let Ok(pair) = WebSurface::open(parent, rect, config, wake) else {
            return false;
        };
        self.surface = Some(pair);
        true
    }
}

// The native caption draws the Bot's avatar. Windows separately asks for
// a small icon for previews and a large one for the taskbar and switcher.
fn cloud_icon(side: u32) -> Option<winit::window::Icon> {
    use koru_draw::icons::{self, IconPack};
    use vello::kurbo::{BezPath, Shape};

    let cloud = icons::vector_def_for(IconPack::Tabler, icons::CLOUD)?;
    let path = BezPath::from_svg(cloud.active_fill_d?).ok()?;
    let [r, g, b, _] = theme::LIGHT.accent.to_rgba8().to_u8_array();
    // Sample the 24-unit catalog path once at launch, with anti-aliased edges.
    let scale = 24.0 / f64::from(side * 2);
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let mut coverage = 0;
            for i in 0..4 {
                let px = (f64::from(2 * x + i % 2) + 0.5) * scale;
                let py = (f64::from(2 * y + i / 2) + 0.5) * scale;
                if path.contains((px, py).into()) {
                    coverage += 1;
                }
            }
            pixels.extend_from_slice(&[r, g, b, (coverage * 255 / 4) as u8]);
        }
    }
    winit::window::Icon::from_rgba(pixels, side, side).ok()
}

impl MultiWindowApp for Viewer {
    type Event = Wake;
    fn windows(&self) -> &[WindowKey] {
        &[WindowKey(1)]
    }
    fn window(&self, _: WindowKey) -> WindowAttributes {
        use winit::platform::windows::WindowAttributesExtWindows;
        Window::default_attributes()
            .with_window_icon(cloud_icon(24))
            .with_taskbar_icon(cloud_icon(64))
            .with_decorations(false)
            .with_title(self.title("Connecting…"))
            .with_inner_size(LogicalSize::new(1120., 760.))
            .with_min_inner_size(LogicalSize::new(480., 360.))
    }
    fn attach(&mut self, proxy: EventLoopProxy<Wake>) {
        if let Some(ticket) = self.ticket.take() {
            match Desktop::start(ticket, proxy) {
                Ok(view) => self.desktop = Some(view),
                Err(_) => self.exit = true,
            }
        } else {
            self.proxy = Some(proxy);
        }
    }
    fn close_requested(&mut self, _: WindowKey) {
        self.exit = true;
    }
    fn should_exit(&self) -> bool {
        self.exit
    }
    fn raw_event(&mut self, _: WindowKey, parent: &Window, event: &WindowEvent) {
        match event {
            WindowEvent::ModifiersChanged(mods) => self.modifiers = mods.state(),
            WindowEvent::Focused(false) => {
                self.modifiers = ModifiersState::empty();
                self.fullscreen_key = None;
                self.menu_keys.clear();
                if self.header.close_menu() {
                    self.overlay = false;
                    parent.request_redraw();
                }
            }
            WindowEvent::KeyboardInput {
                event: key,
                is_synthetic,
                ..
            } if self.local_key(
                &key.logical_key,
                key.physical_key,
                key.state,
                key.repeat,
                *is_synthetic,
            ) =>
            {
                return;
            }
            _ => {}
        }
        if self.desktop.is_some()
            && matches!(
                event,
                WindowEvent::Resized(_) | WindowEvent::RedrawRequested
            )
        {
            let fullscreen = parent.fullscreen().is_some();
            if self.fullscreen != fullscreen {
                self.fullscreen = fullscreen;
                // winit's classic shadow moves the client down one physical
                // pixel in WM_NCCALCSIZE. Remove that strip in full screen
                // so the exact top row delivers cursor events to our header.
                koru_window::frame::apply(
                    parent,
                    theme::p().panel_border,
                    fullscreen || parent.is_maximized(),
                );
                self.overlay = false;
                self.header.hide();
                // The window can already cover the monitor. In that case
                // the caption still changes even without a resize event.
                if matches!(event, WindowEvent::RedrawRequested)
                    && let Some(view) = &mut self.desktop
                {
                    self.exit |= !view.resize(parent.inner_size(), fullscreen);
                }
            }
        }
        if matches!(event, WindowEvent::RedrawRequested) {
            if self.surface.is_none() && self.desktop.is_none() {
                theme::set_dark(parent.theme() == Some(winit::window::Theme::Dark));
                self.exit = !self.open(parent);
            } else if self.controlling.is_some() && !self.ready.replace(true) {
                // The operator recognises this title when reactivating the viewer.
                parent.set_title(&self.title("Local Firecracker"));
            }
        }
        if self.controlling == Some(true)
            && !self.local_pointer(event, parent.scale_factor())
            && let Some(view) = &mut self.desktop
        {
            self.exit |= !view.event(event, parent.scale_factor());
        }
    }
    fn presented(&mut self, _: WindowKey) {
        if self.desktop.is_some() && !self.announced && self.ready.get() {
            self.announced = true;
            let mut stdout = std::io::stdout().lock();
            self.exit |= stdout
                .write_all(b"READY\n")
                .and_then(|_| stdout.flush())
                .is_err();
        }
    }
    fn wake(&mut self, event: Wake) -> bool {
        match event {
            Wake::Frame => {
                if let Some(view) = &mut self.desktop {
                    view.refresh();
                    self.controlling.get_or_insert(true);
                }
                return true;
            }
            Wake::Closed => {
                self.exit = true;
                return false;
            }
            Wake::Web => {}
        }
        let Some((surface, receiver)) = &self.surface else {
            return false;
        };
        let origin = self.url.split_once('#').unwrap().0;
        let mut redraw = false;
        for event in receiver.try_iter() {
            match event {
                WebEvent::Ipc { source, body } if source == origin || source == self.url => {
                    match body.as_str() {
                        "connected" => self.exit |= surface.eval(CONNECT).is_err(),
                        "controlling" | "watching" => {
                            if self.controlling.is_none() {
                                self.exit |= surface.set_visible(true).is_err();
                            }
                            self.controlling = Some(body == "controlling");
                            if self.controlling == Some(true) {
                                let _ = surface.focus();
                            }
                            redraw = true;
                        }
                        "disconnected" => self.exit = true,
                        _ => {}
                    }
                }
                WebEvent::NewWindow { .. } | WebEvent::External { .. } => self.exit = true,
                _ => {}
            }
        }
        redraw
    }
    fn resized(&mut self, _: WindowKey, size: PhysicalSize<u32>, scale: f64) {
        if let Some(view) = &mut self.desktop {
            if size.width > 0 && size.height > 0 {
                self.exit |= !view.resize(size, self.fullscreen);
            }
            return;
        }
        let rect = bounds(size, scale, self.maximized);
        if rect.width > 0
            && rect.height > 0
            && let Some((surface, _)) = &self.surface
        {
            self.exit |= surface.set_bounds(rect).is_err();
        }
    }
    fn resize_direction(
        &self,
        _: WindowKey,
        w: f32,
        h: f32,
        x: f32,
        y: f32,
        max: bool,
    ) -> Option<ResizeDirection> {
        resize::edge(w, h, x, y, max || self.fullscreen)
    }
    fn set_maximised(&mut self, _: WindowKey, max: bool) -> bool {
        std::mem::replace(&mut self.maximized, max) != max
    }
    fn take_window_request(&mut self, _: WindowKey) -> Option<WindowRequest> {
        self.request.take()
    }
    fn take_fullscreen_request(&mut self, _: WindowKey) -> Option<bool> {
        self.fullscreen_request.take()
    }
    fn is_caption(&self, _: WindowKey, x: f32, y: f32) -> bool {
        !self.fullscreen
            && !self.header.menu_open()
            && y < theme::CAPTION_H
            && self.header.hit(x, y).is_none()
    }
    fn pointer_moved(&mut self, _: WindowKey, x: f32, y: f32) -> bool {
        let show = self.reveal_header(y);
        let changed = std::mem::replace(&mut self.overlay, show) != show;
        if self.fullscreen && !show {
            if changed {
                self.header.hide();
            }
            return changed;
        }
        self.header.hover(self.header.hit(x, y)) || changed
    }
    fn pointer_left(&mut self, _: WindowKey) -> bool {
        if std::mem::take(&mut self.overlay) {
            self.header.hide();
            return true;
        }
        let closed = self.header.close_menu();
        self.header.hover(None) || closed
    }
    fn click(&mut self, _: WindowKey, engine: &mut TextEngine, x: f32, y: f32, _: bool) -> bool {
        let hit = self.header.hit(x, y);
        match hit {
            Some(Hit::More) => {
                if !self.header.close_menu() {
                    // Release keys or a drag already held by the guest.
                    if let Some(view) = &mut self.desktop {
                        self.exit |= !view.release();
                    }
                    self.header.open_menu(engine, self.encoding);
                }
                return true;
            }
            Some(Hit::Details) => return false,
            Some(Hit::Encoding(next)) => return self.set_encoding(next),
            _ => {}
        }
        let closed = self.header.close_menu();
        if closed && self.fullscreen && y >= theme::CAPTION_H {
            self.overlay = false;
            self.header.hide();
        }
        match hit {
            Some(Hit::Window(Action::Minimise)) => self.request = Some(WindowRequest::Minimise),
            Some(Hit::Window(Action::ToggleMaximise)) => {
                self.request = Some(WindowRequest::ToggleMaximise)
            }
            Some(Hit::Window(Action::Close)) => self.exit = true,
            Some(Hit::Fullscreen) => self.toggle_fullscreen(),
            Some(mode @ (Hit::Watch | Hit::Control)) => {
                let control = mode == Hit::Control;
                if self.controlling != Some(!control) {
                    return closed;
                }
                if let Some((surface, _)) = &self.surface {
                    // A second click can arrive before the page's IPC reply.
                    // Ask for an explicit mode even on the old toggle-only page.
                    let label = if control {
                        "Take control"
                    } else {
                        "Release control"
                    };
                    self.exit |= surface.eval(&format!(
                        "(()=>{{const b=document.getElementById('control');if(b.textContent==='{label}')b.click()}})()"
                    )).is_err();
                } else {
                    self.controlling = Some(control);
                    if let Some(view) = &mut self.desktop {
                        self.exit |= !view.set_control(control, self.encoding);
                    }
                }
            }
            _ => return closed,
        }
        true
    }
    fn double_click(&mut self, key: WindowKey, engine: &mut TextEngine, x: f32, y: f32) -> bool {
        if self.header.menu_open() || self.header.hit(x, y) == Some(Hit::More) {
            return self.click(key, engine, x, y, false);
        }
        false
    }
    fn right_click(&mut self, _: WindowKey, _: &mut TextEngine, _: f32, _: f32) -> bool {
        self.header.close_menu()
    }
    fn key(
        &mut self,
        _: WindowKey,
        _: &mut TextEngine,
        logical: &Key,
        _: Option<&str>,
        _: ModifiersState,
    ) -> bool {
        if self.header.menu_open() {
            return match logical {
                Key::Named(NamedKey::Escape | NamedKey::Enter) => self.header.close_menu(),
                Key::Named(NamedKey::ArrowLeft) => self.set_encoding(rfb::Encoding::Raw),
                Key::Named(NamedKey::ArrowRight) => self.set_encoding(rfb::Encoding::Zrle),
                _ => false,
            };
        }
        self.fullscreen_request.is_some()
    }
    fn draw(&mut self, _: WindowKey, scene: &mut Scene, engine: &mut TextEngine, w: f32, h: f32) {
        if let Some(view) = &mut self.desktop {
            view.draw(scene, w, h, self.maximized, self.fullscreen);
        }
        if self.fullscreen && !self.overlay {
            self.header.hide();
        } else {
            self.header.draw(
                scene,
                engine,
                w,
                h,
                self.maximized,
                self.overlay,
                self.controlling,
                self.native_title.as_deref(),
                self.encoding,
                self.desktop.as_ref().map(|v| v.last_update.as_str()),
            );
        }
    }
}

pub fn run() -> bool {
    let mut url = String::new();
    if std::io::stdin()
        .take(1024)
        .read_to_string(&mut url)
        .is_err()
    {
        return false;
    }
    let ticket = native::ticket(&url);
    let native_title = ticket.as_ref().map(native::Ticket::title);
    let header = Header::new(ticket.as_ref().and_then(|t| t.avatar));
    if ticket.is_some() {
        url.clear();
    } else if !allowed(&url) || !routes::Routes::read().is_ok_and(|r| r.legacy_viewer_allowed()) {
        return false;
    }
    let ready = Rc::new(Cell::new(false));
    run_windows(|_| Viewer {
        url,
        ticket,
        native_title,
        header,
        ready: ready.clone(),
        ..Default::default()
    })
    .is_ok()
        && ready.get()
}

#[cfg(test)]
mod tests;
