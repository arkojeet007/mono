// SPDX-License-Identifier: MPL-2.0
//! Standalone Koru window for a native RFB connection. Operators already
//! serving a desktop can still launch the previous local WebView viewer.
mod native;
mod rfb;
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
    event::WindowEvent,
    event_loop::EventLoopProxy,
    keyboard::{Key, ModifiersState},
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
    desktop: Option<Desktop>,
    announced: bool,
    proxy: Option<EventLoopProxy<Wake>>,
    ready: Rc<Cell<bool>>,
    controlling: Option<bool>,
    header: Header,
    maximized: bool,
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

impl MultiWindowApp for Viewer {
    type Event = Wake;
    fn windows(&self) -> &[WindowKey] {
        &[WindowKey(1)]
    }
    fn window(&self, _: WindowKey) -> WindowAttributes {
        Window::default_attributes()
            .with_decorations(false)
            .with_title("Koru · Bot’s computer · Connecting…")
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
        if matches!(event, WindowEvent::RedrawRequested) {
            if self.surface.is_none() && self.desktop.is_none() {
                theme::set_dark(parent.theme() == Some(winit::window::Theme::Dark));
                self.exit = !self.open(parent);
            } else if self.controlling.is_some() && !self.ready.replace(true) {
                // The operator recognises this title when reactivating the viewer.
                parent.set_title("Koru · Bot’s computer · Local Firecracker");
            }
        }
        if self.controlling == Some(true)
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
        resize::edge(w, h, x, y, max)
    }
    fn set_maximised(&mut self, _: WindowKey, max: bool) -> bool {
        std::mem::replace(&mut self.maximized, max) != max
    }
    fn take_window_request(&mut self, _: WindowKey) -> Option<WindowRequest> {
        self.request.take()
    }
    fn is_caption(&self, _: WindowKey, x: f32, y: f32) -> bool {
        y < theme::CAPTION_H && self.header.hit(x, y).is_none()
    }
    fn pointer_moved(&mut self, _: WindowKey, x: f32, y: f32) -> bool {
        self.header.hover(self.header.hit(x, y))
    }
    fn pointer_left(&mut self, _: WindowKey) -> bool {
        self.header.hover(None)
    }
    fn click(&mut self, _: WindowKey, _: &mut TextEngine, x: f32, y: f32, _: bool) -> bool {
        match self.header.hit(x, y) {
            Some(Hit::Window(Action::Minimise)) => self.request = Some(WindowRequest::Minimise),
            Some(Hit::Window(Action::ToggleMaximise)) => {
                self.request = Some(WindowRequest::ToggleMaximise)
            }
            Some(Hit::Window(Action::Close) | Hit::End) => self.exit = true,
            Some(Hit::Control) => {
                if let Some(view) = &mut self.desktop {
                    self.exit |= !view.release();
                    self.controlling = self.controlling.map(|enabled| !enabled);
                } else if let Some((surface, _)) = &self.surface {
                    self.exit |= surface
                        .eval("document.getElementById('control').click()")
                        .is_err();
                }
            }
            _ => return false,
        }
        true
    }
    fn key(
        &mut self,
        _: WindowKey,
        _: &mut TextEngine,
        _: &Key,
        _: Option<&str>,
        _: ModifiersState,
    ) -> bool {
        false
    }
    fn draw(&mut self, _: WindowKey, scene: &mut Scene, engine: &mut TextEngine, w: f32, h: f32) {
        if let Some(view) = &mut self.desktop {
            view.draw(scene, w, h, self.maximized);
        }
        self.header
            .draw(scene, engine, w, self.maximized, self.controlling);
    }
}

pub fn run() -> bool {
    let mut url = String::new();
    if std::io::stdin().take(128).read_to_string(&mut url).is_err() {
        return false;
    }
    let ticket = native::ticket(&url);
    if ticket.is_some() {
        url.clear();
    } else if !allowed(&url) {
        return false;
    }
    let ready = Rc::new(Cell::new(false));
    run_windows(|_| Viewer {
        url,
        ticket,
        ready: ready.clone(),
        ..Default::default()
    })
    .is_ok()
        && ready.get()
}

#[cfg(test)]
mod tests;
