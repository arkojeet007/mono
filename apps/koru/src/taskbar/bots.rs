// SPDX-License-Identifier: MPL-2.0
//! A window-level AppUserModelID keeps Bots independent of the workspace
//! without changing the process identity or the workspace Jump List.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::{HWND, PROPERTYKEY},
        System::Com::StructuredStorage::PROPVARIANT,
        UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow},
    },
    core::{GUID, Result},
};
use winit::{
    platform::windows::{IconExtWindows, WindowExtWindows},
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Icon,
};

const ICON: u16 = 3;
// PKEY_AppUserModel_RelaunchCommand, RelaunchIconResource,
// RelaunchDisplayNameResource and ID, in that order. Explorer reads the
// relaunch information when ID is assigned.
const PROPERTIES: [u32; 4] = [2, 3, 4, 5];
fn key(pid: u32) -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid,
    }
}

pub(super) fn root() -> Option<PathBuf> {
    // The launcher expands KORU_ROOT into --root. Follow exactly the root
    // chosen by the running shell, including an interactive root choice.
    let path = koru_workspace_host::cli::root_from_args()?;
    Some(std::path::absolute(&path).unwrap_or(path))
}

pub(super) fn root_id(path: &Path) -> String {
    blake3::hash(path.as_os_str().as_encoded_bytes()).to_hex()[..16].to_string()
}

fn arguments(action: &str, root: Option<&Path>) -> String {
    let mut command = action.to_owned();
    if let Some(path) = root {
        // Double trailing backslashes before a closing Windows argument quote.
        let arg = path.to_string_lossy();
        let trailing = arg.len() - arg.trim_end_matches('\\').len();
        command.push_str(&format!(" --root \"{arg}{}\"", "\\".repeat(trailing)));
    }
    command
}

fn properties(exe: &Path, root: Option<&Path>) -> [String; 4] {
    let command = format!("\"{}\" {}", exe.display(), arguments("--bots", root));
    let mut id = format!("Koru.Bots.{}", koru_channel::segment());
    if let Some(branch) = crate::build_stamp::branch() {
        id.push('.');
        id.push_str(&blake3::hash(branch.as_bytes()).to_hex()[..16]);
    }
    if let Some(path) = root {
        id.push('.');
        id.push_str(&root_id(path));
    }
    [
        command,
        format!("{},-{ICON}", exe.display()),
        "Koru Bots".into(),
        id,
    ]
}

pub(crate) struct Identity {
    store: IPropertyStore,
    // Keep the HWND alive until its property values have been released.
    host: koru_workspace_host::native_surface::SurfaceHost,
    choice: Option<uuid::Uuid>,
    observed: std::sync::Weak<crate::bots_hub::Snapshot>,
    face: Option<(u8, String, bool, u32)>,
    pending: Option<std::sync::mpsc::Receiver<Option<(Icon, Icon)>>>,
}

impl Identity {
    pub(crate) fn attach(host: koru_workspace_host::native_surface::SurfaceHost) -> Option<Self> {
        let window = host.window();
        if let Ok(icon) = Icon::from_resource(ICON, None) {
            window.set_window_icon(Some(icon.clone()));
            window.set_taskbar_icon(Some(icon));
        }
        let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        let exe = std::env::current_exe().ok()?;
        let root = root();
        let values = properties(&exe, root.as_deref());
        let app_id = values[3].clone();
        let bind = || -> Result<Self> {
            // SAFETY: winit owns this live HWND on the current UI thread.
            let store = unsafe { SHGetPropertyStoreForWindow(HWND(handle.hwnd.get() as _))? };
            let identity = Self {
                store,
                host,
                choice: None,
                observed: Default::default(),
                face: None,
                pending: None,
            };
            for (pid, value) in PROPERTIES.into_iter().zip(values) {
                unsafe {
                    identity
                        .store
                        .SetValue(&key(pid), &PROPVARIANT::from(value.as_str()))?
                };
            }
            Ok(identity)
        };
        let identity = bind()
            .inspect_err(|error| tracing::warn!(%error, "Could not set Koru Bots taskbar identity"))
            .ok()?;
        if !cfg!(test) {
            use koru_i18n::{Key, t};
            let lang = crate::format::lang();
            let tasks = [
                (
                    t(lang, Key::FloatChatFocus),
                    arguments("--floating-chat", root.as_deref()),
                    -i32::from(ICON),
                ),
                (
                    t(lang, Key::FloatOpenWorkspace),
                    arguments("--show-workspace", root.as_deref()),
                    0,
                ),
            ];
            let _ = std::thread::Builder::new()
                .name("bots-jump-list".into())
                .spawn(move || {
                    if let Err(error) =
                        super::windows_impl::register_bots_tasks(&app_id, &exe, tasks)
                    {
                        tracing::warn!(%error, "Could not update the Koru Bots taskbar menu");
                    }
                });
        }
        Some(identity)
    }

    pub(crate) fn choose(&mut self, choice: Option<uuid::Uuid>) {
        if self.choice != choice {
            self.choice = choice;
            self.observed = Default::default();
        }
    }

    pub(crate) fn sync(
        &mut self,
        snapshot: Option<&Arc<crate::bots_hub::Snapshot>>,
        engine: &mut koru_draw::text::TextEngine,
    ) {
        let dark = koru_draw::theme::is_dark();
        let size = (32. * self.host.window().scale_factor())
            .round()
            .clamp(16., 128.) as u32;
        if snapshot.map_or(self.face.is_some(), |s| {
            self.observed.as_ptr() != Arc::as_ptr(s)
        }) || self
            .face
            .as_ref()
            .is_some_and(|f| (f.2, f.3) != (dark, size))
        {
            self.observed = snapshot.map(Arc::downgrade).unwrap_or_default();
            let next = snapshot
                .and_then(|s| crate::bubble::Bubble::workspace_face(&s.bots, self.choice))
                .map(|bot| (bot.avatar(), bot.config.name.clone(), dark, size));
            if next != self.face {
                self.face = next;
                // Dropping the previous receiver prevents a late raster from
                // replacing a newer choice or a different workspace's icon.
                self.pending = None;
                if let Some((face, name, ..)) = &self.face {
                    let mut scene = vello::Scene::new();
                    koru_draw::face::Face::new(*face, name).draw(
                        &mut scene,
                        vello::kurbo::Affine::IDENTITY,
                        engine,
                        koru_draw::geometry::Rect::new(0., 0., MASTER as f32, MASTER as f32),
                    );
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.host.render_icon(scene, MASTER, move |pixels| {
                        let _ = tx.send(pixels.and_then(|pixels| render_icons(pixels, size)));
                    });
                    self.pending = Some(rx);
                }
                if self.pending.is_none() {
                    self.apply(None);
                }
            }
        }
    }

    pub(crate) fn receive_icon(&mut self) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                result => self.apply(result.ok().flatten()),
            }
            self.pending = None;
        }
    }

    fn apply(&self, pair: Option<(Icon, Icon)>) {
        if let Some((small, large)) = pair.or_else(|| {
            let default = Icon::from_resource(ICON, None).ok()?;
            Some((default.clone(), default))
        }) {
            self.host.window().set_window_icon(Some(small));
            self.host.window().set_taskbar_icon(Some(large));
        }
    }
}

const MASTER: u32 = 256;

fn render_icons(pixels: koru_window::offscreen::Rgba, size: u32) -> Option<(Icon, Icon)> {
    let master = image::RgbaImage::from_raw(MASTER, MASTER, pixels.bytes)?;
    let icon = |side| {
        let pixels = koru_draw::brand::resample_icon(&master, side);
        Icon::from_rgba(pixels.into_raw(), side, side).ok()
    };
    Some((icon(size / 2)?, icon(size)?))
}

impl Drop for Identity {
    fn drop(&mut self) {
        // SHGetPropertyStoreForWindow requires VT_EMPTY before destruction,
        // including after a partially failed setup.
        for pid in PROPERTIES.into_iter().rev() {
            unsafe {
                let _ = self.store.SetValue(&key(pid), &PROPVARIANT::default());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn bot_taskbar_icons_render_at_normal_and_high_dpi() {
        let warmed = koru_window::renderer::Warmup::start().take().unwrap();
        let (id, mut renderer) = warmed.renderer.unwrap();
        let device = &warmed.context.devices[id];
        let mut engine = koru_draw::text::TextEngine::new();
        for (face, size) in [(0, 32), (koru_draw::face::FACE_COUNT, 64)] {
            let mut scene = vello::Scene::new();
            koru_draw::face::Face::new(face, "Scout").draw(
                &mut scene,
                vello::kurbo::Affine::IDENTITY,
                &mut engine,
                koru_draw::geometry::Rect::new(0., 0., MASTER as f32, MASTER as f32),
            );
            let pending = koru_window::offscreen::submit_with(
                &mut renderer,
                device,
                &scene,
                MASTER,
                MASTER,
                vello::peniko::Color::from_rgba8(0, 0, 0, 0),
            )
            .unwrap();
            let result = std::thread::spawn(move || render_icons(pending.read().unwrap(), size));
            assert!(result.join().unwrap().is_some());
        }
    }

    #[test]
    fn task_links_share_the_pinned_root_and_escape_trailing_backslashes() {
        for action in ["--floating-chat", "--show-workspace"] {
            assert_eq!(arguments(action, None), action);
            assert_eq!(
                arguments(action, Some(Path::new(r"C:\Koru data\"))),
                format!(r#"{action} --root "C:\Koru data\\""#)
            );
        }
    }

    #[test]
    fn pins_relaunch_the_same_exe_and_distinguish_custom_roots() {
        let exe = Path::new(r"C:\Program Files\Koru\koru.exe");
        let plain = properties(exe, None);
        let custom = properties(exe, Some(Path::new(r"D:\Test data\Float")));
        assert_eq!(plain[0], r#""C:\Program Files\Koru\koru.exe" --bots"#);
        assert_eq!(
            custom[0],
            format!(r#"{} --root "D:\Test data\Float""#, plain[0])
        );
        assert_eq!(custom[1], r"C:\Program Files\Koru\koru.exe,-3");
        assert_eq!(custom[2], "Koru Bots");
        assert_ne!(custom[3], plain[3]);
        assert!(!custom[3].contains(' ') && custom[3].len() <= 128);
    }
}
