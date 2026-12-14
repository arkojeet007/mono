// SPDX-License-Identifier: MPL-2.0
//! Standalone Koru window for the opt-in Windows VM preview. WebView2
//! creation can block. Keep it off the workspace window's event loop and
//! never open a Profile, save a tab or share the Support WebView context.
use koru_webview::{Navigation, PhysicalRect, WebConfig, WebEvent, WebSurface};
use std::{io::Read, sync::mpsc::Receiver};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    window::{Window, WindowId},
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

struct Viewer {
    surface: Option<(WebSurface, Receiver<WebEvent>)>,
    parent: Option<Window>,
    url: String,
    wake: EventLoopProxy<()>,
    ready: bool,
}
fn bounds(size: PhysicalSize<u32>) -> PhysicalRect {
    PhysicalRect {
        x: 0,
        y: 0,
        width: size.width,
        height: size.height,
    }
}
impl ApplicationHandler for Viewer {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.parent.is_some() {
            return;
        }
        let Ok(window) = events.create_window(
            Window::default_attributes()
                .with_title("Koru · Bot’s computer · Connecting…")
                .with_inner_size(LogicalSize::new(1120., 760.))
                .with_min_inner_size(LogicalSize::new(480., 360.)),
        ) else {
            events.exit();
            return;
        };
        window.request_redraw();
        self.parent = Some(window);
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(parent) = self.parent.as_ref() else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::RedrawRequested if self.surface.is_none() => {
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
                let proxy = self.wake.clone();
                let wake = move || {
                    let _ = proxy.send_event(());
                };
                let Ok((surface, receiver)) =
                    WebSurface::open(parent, bounds(parent.inner_size()), config, wake)
                else {
                    events.exit();
                    return;
                };
                if surface.set_visible(true).is_err() {
                    events.exit();
                    return;
                }
                self.surface = Some((surface, receiver));
            }
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                if let Some((surface, _)) = &self.surface {
                    let _ = surface.set_bounds(bounds(size));
                }
            }
            _ => {}
        }
    }
    fn user_event(&mut self, events: &ActiveEventLoop, _: ()) {
        let Some((_, receiver)) = &self.surface else {
            return;
        };
        let origin = self.url.split_once('#').unwrap().0;
        for event in receiver.try_iter() {
            match event {
                WebEvent::Ipc { source, body } if source == origin || source == self.url => {
                    if body == "connected" {
                        self.ready = true;
                        if let Some(parent) = &self.parent {
                            parent.set_title("Koru · Bot’s computer · Local Firecracker");
                        }
                    } else if body == "disconnected" {
                        events.exit()
                    }
                }
                WebEvent::NewWindow { .. } | WebEvent::External { .. } => events.exit(),
                _ => {}
            }
        }
    }
}

pub fn run() -> bool {
    let mut url = String::new();
    if std::io::stdin().take(128).read_to_string(&mut url).is_err() || !allowed(&url) {
        return false;
    }
    let Ok(events) = EventLoop::new() else {
        return false;
    };
    let mut viewer = Viewer {
        surface: None,
        parent: None,
        url,
        wake: events.create_proxy(),
        ready: false,
    };
    events.run_app(&mut viewer).is_ok() && viewer.ready
}

#[cfg(test)]
mod tests;
