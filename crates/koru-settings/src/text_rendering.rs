// SPDX-License-Identifier: MPL-2.0

//! Text raster preferences, independent of layout and tuned per GPU backend.
use serde::{Deserialize, Serialize};

pub const DEFAULT_HEADING_WEIGHT: u16 = 600;
pub fn default_heading_weight() -> u16 {
    DEFAULT_HEADING_WEIGHT
}

#[cfg(test)]
mod tests;

/// The resolved GPU backend a window draws on.
///
/// On Windows, `Auto` resolves to [`Self::Dx12`], so `Auto` and explicit `DX12`
/// share one bucket while `Vulkan` keeps its own defaults and overrides.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TextRenderingBackend {
    Dx12,
    Vulkan,
    Gl,
    Metal,
}

impl TextRenderingBackend {
    pub const ALL: [Self; 4] = [Self::Dx12, Self::Vulkan, Self::Gl, Self::Metal];

    pub const fn platform_default() -> Self {
        #[cfg(target_os = "windows")]
        {
            Self::Dx12
        }
        #[cfg(target_os = "macos")]
        {
            Self::Metal
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            Self::Vulkan
        }
    }

    pub const fn token(self) -> &'static str {
        match self {
            Self::Dx12 => "dx12",
            Self::Vulkan => "vulkan",
            Self::Gl => "gl",
            Self::Metal => "metal",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "dx12" => Some(Self::Dx12),
            "vulkan" => Some(Self::Vulkan),
            "gl" => Some(Self::Gl),
            "metal" => Some(Self::Metal),
            _ => None,
        }
    }

    pub const fn to_u8(self) -> u8 {
        match self {
            Self::Dx12 => 0,
            Self::Vulkan => 1,
            Self::Gl => 2,
            Self::Metal => 3,
        }
    }

    pub const fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::Dx12,
            1 => Self::Vulkan,
            2 => Self::Gl,
            3 => Self::Metal,
            _ => Self::platform_default(),
        }
    }
}

impl Default for TextRenderingBackend {
    fn default() -> Self {
        Self::platform_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextAntialiasing {
    Area,
    Msaa8,
    Msaa16,
}

impl TextAntialiasing {
    pub const ALL: [Self; 3] = [Self::Area, Self::Msaa8, Self::Msaa16];
    pub const fn token(self) -> &'static str {
        match self {
            Self::Area => "area",
            Self::Msaa8 => "msaa8",
            Self::Msaa16 => "msaa16",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.token() == value)
    }
}

impl Default for TextAntialiasing {
    fn default() -> Self {
        TextRendering::DEFAULT.antialiasing
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct TextRendering {
    pub hinting: bool,
    pub antialiasing: TextAntialiasing,
    /// Physical pixels, in both axes, applied after DPI and document zoom.
    pub offset: f32,
    pub gamma: f32,
    /// Fraction of geometric pixel coverage, before brush opacity.
    pub cutoff: f32,
}

impl TextRendering {
    /// Neutral baseline used on platforms/backends without custom tuning.
    const NEUTRAL: Self = Self {
        hinting: true,
        antialiasing: TextAntialiasing::Area,
        offset: 0.0,
        gamma: 1.0,
        cutoff: 0.0,
    };

    /// Built-in defaults for a specific resolved GPU backend and theme.
    ///
    /// Windows DX12 (including Auto) and Vulkan share light defaults.
    /// Dark mode and saved overrides remain specific to each backend.
    pub const fn defaults_for(backend: TextRenderingBackend, dark: bool) -> Self {
        #[cfg(target_os = "windows")]
        {
            match (backend, dark) {
                (TextRenderingBackend::Dx12 | TextRenderingBackend::Vulkan, false) => Self {
                    gamma: 1.25,
                    ..Self::NEUTRAL
                },
                (TextRenderingBackend::Vulkan, true) => Self {
                    hinting: true,
                    antialiasing: TextAntialiasing::Msaa16,
                    offset: 0.0,
                    gamma: 0.75,
                    cutoff: 0.15,
                },
                _ => Self::NEUTRAL,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (backend, dark);
            Self::NEUTRAL
        }
    }

    /// Defaults for the platform's default backend (DX12 on Windows).
    pub const DEFAULT: Self = Self::defaults_for(TextRenderingBackend::platform_default(), false);
    pub const DARK_DEFAULT: Self =
        Self::defaults_for(TextRenderingBackend::platform_default(), true);

    pub const fn defaults(dark: bool) -> Self {
        if dark {
            Self::DARK_DEFAULT
        } else {
            Self::DEFAULT
        }
    }

    pub fn validate(self) -> Result<(), crate::Invalid> {
        self.patch().validate()
    }

    pub fn from_section(section: &crate::GlobalSettings) -> Self {
        Self {
            hinting: section.text_hinting,
            antialiasing: section.text_antialiasing,
            offset: section.text_offset,
            gamma: section.text_gamma,
            cutoff: section.text_cutoff,
        }
    }

    pub fn patch(self) -> crate::GlobalPatch {
        crate::GlobalPatch {
            text_hinting: Some(self.hinting),
            text_antialiasing: Some(self.antialiasing),
            text_offset: Some(self.offset),
            text_gamma: Some(self.gamma),
            text_cutoff: Some(self.cutoff),
            ..Default::default()
        }
    }
}

/// Optional per-theme overrides for one GPU backend. Absent themes follow
/// [`TextRendering::defaults_for`] for that backend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct TextRenderingBackendPrefs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<TextRendering>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<TextRendering>,
}

impl TextRenderingBackendPrefs {
    pub fn is_empty(&self) -> bool {
        self.light.is_none() && self.dark.is_none()
    }

    pub fn validate(&self) -> Result<(), crate::Invalid> {
        if let Some(light) = self.light {
            light.validate()?;
        }
        if let Some(dark) = self.dark {
            dark.validate()?;
        }
        Ok(())
    }

    fn normalized(self, backend: TextRenderingBackend) -> Option<Self> {
        let light = self
            .light
            .filter(|v| *v != TextRendering::defaults_for(backend, false));
        let dark = self
            .dark
            .filter(|v| *v != TextRendering::defaults_for(backend, true));
        let prefs = Self { light, dark };
        (!prefs.is_empty()).then_some(prefs)
    }
}

/// Per-GPU-backend text rendering overrides, stored device-locally in
/// `desktop-v1.json`. Absent entries follow each backend's built-in defaults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default)]
pub struct TextRenderingBackends {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dx12: Option<TextRenderingBackendPrefs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vulkan: Option<TextRenderingBackendPrefs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gl: Option<TextRenderingBackendPrefs>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metal: Option<TextRenderingBackendPrefs>,
}

impl TextRenderingBackends {
    pub fn is_empty(&self) -> bool {
        self.dx12.is_none() && self.vulkan.is_none() && self.gl.is_none() && self.metal.is_none()
    }

    pub fn get(&self, backend: TextRenderingBackend) -> Option<TextRenderingBackendPrefs> {
        match backend {
            TextRenderingBackend::Dx12 => self.dx12,
            TextRenderingBackend::Vulkan => self.vulkan,
            TextRenderingBackend::Gl => self.gl,
            TextRenderingBackend::Metal => self.metal,
        }
    }

    fn slot_mut(
        &mut self,
        backend: TextRenderingBackend,
    ) -> &mut Option<TextRenderingBackendPrefs> {
        match backend {
            TextRenderingBackend::Dx12 => &mut self.dx12,
            TextRenderingBackend::Vulkan => &mut self.vulkan,
            TextRenderingBackend::Gl => &mut self.gl,
            TextRenderingBackend::Metal => &mut self.metal,
        }
    }

    /// Record `prefs` as the active choices for `backend`, storing only themes
    /// that differ from that backend's defaults.
    pub fn set(&mut self, backend: TextRenderingBackend, prefs: TextRenderingPreferences) {
        let entry = TextRenderingBackendPrefs {
            light: Some(prefs.light),
            dark: Some(prefs.dark),
        }
        .normalized(backend);
        *self.slot_mut(backend) = entry;
    }

    pub fn normalized(self) -> Self {
        Self {
            dx12: self
                .dx12
                .and_then(|p| p.normalized(TextRenderingBackend::Dx12)),
            vulkan: self
                .vulkan
                .and_then(|p| p.normalized(TextRenderingBackend::Vulkan)),
            gl: self.gl.and_then(|p| p.normalized(TextRenderingBackend::Gl)),
            metal: self
                .metal
                .and_then(|p| p.normalized(TextRenderingBackend::Metal)),
        }
    }

    pub fn validate(&self) -> Result<(), crate::Invalid> {
        for entry in [self.dx12, self.vulkan, self.gl, self.metal]
            .into_iter()
            .flatten()
        {
            entry.validate()?;
        }
        Ok(())
    }
}

/// Independent overrides for the two resolved themes. System follows the OS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextRenderingPreferences {
    pub light: TextRendering,
    pub dark: TextRendering,
}
impl TextRenderingPreferences {
    pub const DEFAULT: Self = Self {
        light: TextRendering::DEFAULT,
        dark: TextRendering::DARK_DEFAULT,
    };

    pub const fn defaults_for(backend: TextRenderingBackend) -> Self {
        Self {
            light: TextRendering::defaults_for(backend, false),
            dark: TextRendering::defaults_for(backend, true),
        }
    }

    /// Resolve the light and dark text-rendering settings for `backend`.
    ///
    /// Device-local per-backend overrides win. When absent on the platform's
    /// default backend, legacy roaming `text_*` fields still apply so older
    /// configs and API patches keep working; other backends fall back to their
    /// own built-in defaults rather than inheriting another backend's tuning.
    pub fn from_section_for(
        section: &crate::GlobalSettings,
        backend: TextRenderingBackend,
    ) -> Self {
        let overrides = section.text_rendering_backends.get(backend);
        let legacy_light = TextRendering::from_section(section);
        let legacy_dark = TextRendering {
            hinting: section.text_hinting_dark,
            antialiasing: section.text_antialiasing_dark,
            offset: section.text_offset_dark,
            gamma: section.text_gamma_dark,
            cutoff: section.text_cutoff_dark,
        };
        let is_default_backend = backend == TextRenderingBackend::platform_default();
        let light = overrides.and_then(|o| o.light).unwrap_or_else(|| {
            if is_default_backend {
                legacy_light
            } else {
                TextRendering::defaults_for(backend, false)
            }
        });
        let dark = overrides.and_then(|o| o.dark).unwrap_or_else(|| {
            if is_default_backend {
                legacy_dark
            } else {
                TextRendering::defaults_for(backend, true)
            }
        });
        Self { light, dark }
    }

    pub fn from_section(section: &crate::GlobalSettings) -> Self {
        Self::from_section_for(section, TextRenderingBackend::platform_default())
    }

    pub fn for_theme(self, dark: bool) -> TextRendering {
        if dark { self.dark } else { self.light }
    }
}
impl Default for TextRenderingPreferences {
    fn default() -> Self {
        Self::DEFAULT
    }
}
impl Default for TextRendering {
    fn default() -> Self {
        Self::DEFAULT
    }
}
pub(crate) fn default_hinting() -> bool {
    TextRendering::DEFAULT.hinting
}
pub(crate) fn default_offset() -> f32 {
    TextRendering::DEFAULT.offset
}
pub(crate) fn default_gamma() -> f32 {
    TextRendering::DEFAULT.gamma
}
pub(crate) fn default_cutoff() -> f32 {
    TextRendering::DEFAULT.cutoff
}
pub(crate) fn default_dark_gamma() -> f32 {
    TextRendering::DARK_DEFAULT.gamma
}
pub(crate) fn default_dark_cutoff() -> f32 {
    TextRendering::DARK_DEFAULT.cutoff
}
