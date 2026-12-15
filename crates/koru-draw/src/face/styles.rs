// SPDX-License-Identifier: MPL-2.0

//! **Faces in DiceBear's other styles** (Steven, 2026-11-23): Cameo, Clay,
//! Critters, Cutouts, Gaze, Line Face, Lorelei Neutral, Marbles, Moods, Open
//! Peeps, Pixel Art, Pixel Art Neutral, Thumbs, Voxel Art and Voxel Bot.
//!
//! **Provenance.** Each style is DiceBear's own definition file from
//! `@dicebear/styles` 10.6.0, every one of them CC0 1.0 (the licence is in
//! the file's `meta`, and recorded in `licensing/THIRD-PARTY.md`). The files
//! are bundled as they were published (`assets/dicebear/`); no DiceBear code
//! is linked and nothing is fetched.
//!
//! **What a face is.** A style's definition is a canvas of elements, some of
//! them *components* — eyes, mouth, hair — each with several drawn
//! variants, plus named color palettes. A face picks one variant of each
//! component and one value of each palette, from a seed. Here the seed is
//! fixed per face: each style offers [`FACES_PER_STYLE`] faces, and face `n`
//! of a style is always the same picture on every device.
//!
//! **What is drawn.** The SVG subset the definitions use: `path`, `circle`,
//! `ellipse` and `rect`, inside `g` groups with transforms, fills, strokes
//! and their opacities, `clip-path` (and `mask`, drawn as a clip). `<style>`
//! (CSS motion) and filters are left out: a face here is still.

use std::collections::HashMap;
use std::sync::OnceLock;

use peniko::{Color, Fill};
use serde_json::Value;
use vello::Scene;
use vello::kurbo::{Affine, BezPath, Cap, Circle, Ellipse, Join, Rect, RoundedRect, Shape, Stroke};

/// How many faces each style offers. **Frozen**: a Bot stores its face's
/// number, and the faces after these are numbered from here.
pub const FACES_PER_STYLE: u8 = 12;

/// The styles, in their frozen order: a face's number names its style by
/// this order, so a new style is only ever appended. `(label, definition)`.
pub const STYLES: [(&str, &str); 15] = [
    ("Cameo", include_str!("../../assets/dicebear/cameo.json")),
    ("Clay", include_str!("../../assets/dicebear/clay.json")),
    (
        "Critters",
        include_str!("../../assets/dicebear/critters.json"),
    ),
    (
        "Cutouts",
        include_str!("../../assets/dicebear/cutouts.json"),
    ),
    ("Gaze", include_str!("../../assets/dicebear/gaze.json")),
    (
        "Line Face",
        include_str!("../../assets/dicebear/line-face.json"),
    ),
    (
        "Lorelei Neutral",
        include_str!("../../assets/dicebear/lorelei-neutral.json"),
    ),
    (
        "Marbles",
        include_str!("../../assets/dicebear/marbles.json"),
    ),
    ("Moods", include_str!("../../assets/dicebear/moods.json")),
    (
        "Open Peeps",
        include_str!("../../assets/dicebear/open-peeps.json"),
    ),
    (
        "Pixel Art",
        include_str!("../../assets/dicebear/pixel-art.json"),
    ),
    (
        "Pixel Art Neutral",
        include_str!("../../assets/dicebear/pixel-art-neutral.json"),
    ),
    ("Thumbs", include_str!("../../assets/dicebear/thumbs.json")),
    (
        "Voxel Art",
        include_str!("../../assets/dicebear/voxel-art.json"),
    ),
    (
        "Voxel Bot",
        include_str!("../../assets/dicebear/voxel-bot.json"),
    ),
];

/// The faces of every style together.
pub const STYLED_FACES: u16 = STYLES.len() as u16 * FACES_PER_STYLE as u16;

/// A parsed definition, kept for the process and parsed per style on first use
/// so opening one Bot never pays to parse all fifteen files up front.
fn definition(style: usize) -> Option<&'static Value> {
    static PARSED: [OnceLock<Option<Value>>; STYLES.len()] =
        [const { OnceLock::new() }; STYLES.len()];
    PARSED
        .get(style)?
        .get_or_init(|| serde_json::from_str(STYLES[style].1).ok())
        .as_ref()
}

/// A small, stable generator: the same seed gives the same face everywhere.
struct Picks(u64);

impl Picks {
    fn new(style: usize, face: u8) -> Self {
        // FNV-1a over the style's label, then the face's number.
        let mut seed: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in STYLES[style].0.bytes().chain([face, 0x5a]) {
            seed ^= u64::from(byte);
            seed = seed.wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self(seed)
    }

    /// splitmix64.
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `0.0..1.0`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

/// What one face of a style chose.
struct Chosen<'a> {
    /// Per component: the elements of its variant, and where its random
    /// placement moves it; absent when an optional component is left out.
    components: HashMap<&'a str, (&'a [Value], Affine)>,
    colors: HashMap<&'a str, Color>,
}

/// **A style's motion**, read once per style on first use: the CSS of its
/// *animation* component's `medium` variant, the speed a face plays at. Empty
/// for a still style.
fn motion(style: usize) -> &'static super::motion::Motion {
    static READ: [OnceLock<super::motion::Motion>; STYLES.len()] =
        [const { OnceLock::new() }; STYLES.len()];
    static EMPTY: OnceLock<super::motion::Motion> = OnceLock::new();
    let Some(slot) = READ.get(style) else {
        return EMPTY.get_or_init(super::motion::Motion::default);
    };
    slot.get_or_init(|| {
        let Some(definition) = definition(style) else {
            return super::motion::Motion::default();
        };
        let mut css = Vec::new();
        css_in(
            &definition["components"]["animation"]["variants"][PLAYED],
            &mut css,
        );
        super::motion::Motion::parse(&css)
    })
}

/// The animation variant a moving face draws: DiceBear's middle speed.
const PLAYED: &str = "medium";

/// Every `<style>` block's text under `node`.
fn css_in<'a>(node: &'a Value, out: &mut Vec<&'a str>) {
    match node {
        Value::Object(map) => {
            if map.get("name").and_then(Value::as_str) == Some("style") {
                for child in map
                    .get("children")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(text) = child.get("value").and_then(Value::as_str) {
                        out.push(text);
                    }
                }
            }
            for value in map.values() {
                css_in(value, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| css_in(item, out)),
        _ => {}
    }
}

/// Whether a style moves when its face is told to.
pub fn animated(style: usize) -> bool {
    !motion(style).is_empty()
}

fn choose(style: usize, face: u8, definition: &Value, moving: bool) -> Chosen<'_> {
    let mut picks = Picks::new(style, face);
    let mut components = HashMap::new();
    if let Some(all) = definition["components"].as_object() {
        // Sorted by name, so the order of picks never depends on the map.
        let mut names: Vec<&String> = all.keys().collect();
        names.sort();
        for name in names {
            let component = &all[name];
            let shown = component["probability"]
                .as_f64()
                .is_none_or(|percent| picks.unit() * 100.0 < percent);
            let Some(variants) = component["variants"].as_object() else {
                continue;
            };
            let mut keys: Vec<&String> = variants.keys().collect();
            keys.sort();
            let weights: Vec<f64> = keys
                .iter()
                .map(|key| variants[*key]["weight"].as_f64().unwrap_or(1.0).max(0.0))
                .collect();
            let total: f64 = weights.iter().sum();
            let mut at = picks.unit() * total;
            let mut index = keys.len().saturating_sub(1);
            for (i, weight) in weights.iter().enumerate() {
                if at < *weight {
                    index = i;
                    break;
                }
                at -= weight;
            }
            let placement = placement(component, &mut picks);
            if !shown || keys.is_empty() {
                continue;
            }
            // A moving face draws the played animation, which may bring
            // parts of its own (Voxel's closing eyelids); a still one, the
            // pick — `none` by DiceBear's weights. The picks are the same
            // either way, so moving never changes the face.
            let variant = if moving && name == "animation" && variants.contains_key(PLAYED) {
                PLAYED
            } else {
                keys[index].as_str()
            };
            let elements = variants[variant]["elements"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            components.insert(name.as_str(), (elements, placement));
        }
    }
    let mut colors: HashMap<&str, Color> = HashMap::new();
    if let Some(all) = definition["colors"].as_object() {
        // A palette that must differ from, or contrast with, another is
        // chosen after it.
        let mut names: Vec<&String> = all.keys().collect();
        names.sort_by_key(|name| {
            let palette = &all[*name];
            (
                palette.get("notEqualTo").is_some() || palette.get("contrastTo").is_some(),
                name.as_str(),
            )
        });
        for name in names {
            let palette = &all[name];
            let values: Vec<Color> = palette["values"]
                .as_array()
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|v| v.as_str().and_then(hex))
                        .collect()
                })
                .unwrap_or_default();
            if values.is_empty() {
                continue;
            }
            let avoid: Vec<Color> = palette["notEqualTo"]
                .as_array()
                .map(|names| {
                    names
                        .iter()
                        .filter_map(|n| n.as_str().and_then(|n| colors.get(n)).copied())
                        .collect()
                })
                .unwrap_or_default();
            let allowed: Vec<Color> = values
                .iter()
                .copied()
                .filter(|value| !avoid.contains(value))
                .collect();
            let allowed = if allowed.is_empty() { values } else { allowed };
            let chosen = match palette["contrastTo"]
                .as_str()
                .and_then(|other| colors.get(other))
            {
                // The value that stands furthest from the other's lightness.
                Some(other) => *allowed
                    .iter()
                    .max_by(|a, b| {
                        let (la, lb) = (
                            (luminance(**a) - luminance(*other)).abs(),
                            (luminance(**b) - luminance(*other)).abs(),
                        );
                        la.total_cmp(&lb)
                    })
                    .expect("not empty"),
                None => allowed[picks.below(allowed.len())],
            };
            colors.insert(name.as_str(), chosen);
        }
    }
    Chosen { components, colors }
}

/// A component's own random turn, shift and size, about its centre.
fn placement(component: &Value, picks: &mut Picks) -> Affine {
    let range = |value: &Value, picks: &mut Picks| -> f64 {
        let (min, max) = (
            value["min"].as_f64().unwrap_or(0.0),
            value["max"].as_f64().unwrap_or(0.0),
        );
        if max <= min {
            return min;
        }
        let step = value["step"].as_f64().filter(|s| *s > 0.0);
        let raw = min + picks.unit() * (max - min);
        step.map_or(raw, |step| min + ((raw - min) / step).round() * step)
    };
    let (w, h) = (
        component["width"].as_f64().unwrap_or(0.0),
        component["height"].as_f64().unwrap_or(0.0),
    );
    let centre = (w * 0.5, h * 0.5);
    let mut placed = Affine::IDENTITY;
    if let Some(translate) = component.get("translate") {
        let x = translate.get("x").map_or(0.0, |x| range(x, picks));
        let y = translate.get("y").map_or(0.0, |y| range(y, picks));
        placed = Affine::translate((x, y)) * placed;
    }
    if let Some(rotate) = component.get("rotate") {
        let degrees = range(rotate, picks);
        placed = placed
            * Affine::translate(centre)
            * Affine::rotate(degrees.to_radians())
            * Affine::translate((-centre.0, -centre.1));
    }
    if let Some(scale) = component.get("scale") {
        let factor = range(scale, picks);
        if factor > 0.0 {
            placed = placed
                * Affine::translate(centre)
                * Affine::scale(factor)
                * Affine::translate((-centre.0, -centre.1));
        }
    }
    placed
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
fn hex(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    let value = |range: std::ops::Range<usize>| u8::from_str_radix(digits.get(range)?, 16).ok();
    let short = |i: usize| value(i..i + 1).map(|v| v * 17);
    match digits.len() {
        3 => Some(Color::from_rgba8(short(0)?, short(1)?, short(2)?, 255)),
        6 => Some(Color::from_rgba8(
            value(0..2)?,
            value(2..4)?,
            value(4..6)?,
            255,
        )),
        8 => Some(Color::from_rgba8(
            value(0..2)?,
            value(2..4)?,
            value(4..6)?,
            value(6..8)?,
        )),
        _ => None,
    }
}

fn luminance(color: Color) -> f32 {
    let [r, g, b, _] = color.components;
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The paint an element inherits from the groups around it.
#[derive(Clone)]
struct Paint {
    fill: Option<Color>,
    stroke: Option<Color>,
    stroke_width: f64,
    cap: Cap,
    join: Join,
    fill_opacity: f32,
    stroke_opacity: f32,
    opacity: f32,
    even_odd: bool,
}

impl Default for Paint {
    fn default() -> Self {
        Self {
            fill: Some(Color::from_rgba8(0, 0, 0, 255)),
            stroke: None,
            stroke_width: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            opacity: 1.0,
            even_odd: false,
        }
    }
}

/// Draws one face's elements.
struct Painter<'a> {
    chosen: &'a Chosen<'a>,
    /// Every element with an `id` the face may refer to: clip paths, masks.
    ids: HashMap<&'a str, &'a Value>,
    /// The style's motion and how far into it the face is, while it moves.
    motion: Option<(&'a super::motion::Motion, f64)>,
}

impl<'a> Painter<'a> {
    /// A text attribute, or a color reference resolved.
    fn color(&self, value: &Value) -> Option<Option<Color>> {
        match value {
            Value::String(text) if text == "none" => Some(None),
            Value::String(text) => Some(hex(text)),
            Value::Object(reference) if reference.get("type") == Some(&Value::from("color")) => {
                let name = reference.get("name")?.as_str()?;
                Some(self.chosen.colors.get(name).copied())
            }
            _ => None,
        }
    }

    fn inherit(&self, attributes: &Value, outer: &Paint) -> Paint {
        let mut paint = outer.clone();
        let number = |key: &str| attributes.get(key).and_then(attribute_number);
        if let Some(fill) = attributes.get("fill").and_then(|v| self.color(v)) {
            paint.fill = fill;
        }
        if let Some(stroke) = attributes.get("stroke").and_then(|v| self.color(v)) {
            paint.stroke = stroke;
        }
        if let Some(width) = number("stroke-width") {
            paint.stroke_width = width;
        }
        if let Some(opacity) = number("fill-opacity") {
            paint.fill_opacity = opacity as f32;
        }
        if let Some(opacity) = number("stroke-opacity") {
            paint.stroke_opacity = opacity as f32;
        }
        if let Some(opacity) = number("opacity") {
            // Group opacity, applied to each paint inside it.
            paint.opacity *= opacity as f32;
        }
        if let Some(rule) = attributes.get("fill-rule").and_then(Value::as_str) {
            paint.even_odd = rule == "evenodd";
        }
        match attributes.get("stroke-linecap").and_then(Value::as_str) {
            Some("round") => paint.cap = Cap::Round,
            Some("square") => paint.cap = Cap::Square,
            Some("butt") => paint.cap = Cap::Butt,
            _ => {}
        }
        match attributes.get("stroke-linejoin").and_then(Value::as_str) {
            Some("round") => paint.join = Join::Round,
            Some("bevel") => paint.join = Join::Bevel,
            Some("miter") => paint.join = Join::Miter,
            _ => {}
        }
        paint
    }

    fn draw_all(&self, scene: &mut Scene, at: Affine, nodes: &'a [Value], paint: &Paint) {
        for node in nodes {
            self.draw(scene, at, node, paint);
        }
    }

    fn draw(&self, scene: &mut Scene, at: Affine, node: &'a Value, outer: &Paint) {
        let attributes = &node["attributes"];
        let mut here = at
            * attributes
                .get("transform")
                .and_then(Value::as_str)
                .map_or(Affine::IDENTITY, transform);
        let mut paint = self.inherit(attributes, outer);
        // The style's own motion: a class with an animation moves about
        // its pivot, and an animated opacity replaces the attribute's.
        if let Some((motion, elapsed)) = self.motion
            && let Some(class) = attributes.get("class").and_then(Value::as_str)
        {
            let moved = motion.moved(class, elapsed, || self.bounds(node));
            if let Some(transform) = moved.transform {
                here *= transform;
            }
            if let Some(opacity) = moved.opacity {
                paint.opacity = outer.opacity * opacity as f32;
            }
        }
        let clip = ["clip-path", "mask"]
            .into_iter()
            .filter_map(|key| attributes.get(key).and_then(Value::as_str))
            .find_map(|reference| self.clip_shape(reference));
        if let Some(shape) = &clip {
            scene.push_clip_layer(Fill::NonZero, here, shape);
        }
        match (node["type"].as_str(), node["name"].as_str()) {
            (Some("component"), Some(name)) => {
                if let Some((elements, placed)) = self.chosen.components.get(name) {
                    self.draw_all(scene, here * *placed, elements, &paint);
                }
            }
            (Some("element"), Some("g")) => {
                if let Some(children) = node["children"].as_array() {
                    self.draw_all(scene, here, children, &paint);
                }
            }
            (Some("element"), Some(name)) => {
                if let Some(shape) = element_shape(name, attributes) {
                    self.paint_shape(scene, here, &shape, &paint);
                }
            }
            _ => {}
        }
        if clip.is_some() {
            scene.pop_layer();
        }
    }

    fn paint_shape(&self, scene: &mut Scene, at: Affine, shape: &BezPath, paint: &Paint) {
        paint_shape_with_opacity(scene, at, shape, paint, paint.opacity);
    }

    /// The box of everything `node` draws, in its own space (before its
    /// own transform): the pivot of a `fill-box` animation.
    fn bounds(&self, node: &Value) -> Option<Rect> {
        let mut path = BezPath::new();
        self.collect(node, Affine::IDENTITY, true, &mut path);
        (!path.elements().is_empty()).then(|| path.bounding_box())
    }

    fn collect(&self, node: &Value, at: Affine, own: bool, path: &mut BezPath) {
        let attributes = &node["attributes"];
        let here = if own {
            at
        } else {
            at * attributes
                .get("transform")
                .and_then(Value::as_str)
                .map_or(Affine::IDENTITY, transform)
        };
        match (node["type"].as_str(), node["name"].as_str()) {
            (Some("component"), Some(name)) => {
                if let Some((elements, placed)) = self.chosen.components.get(name) {
                    for element in *elements {
                        self.collect(element, here * *placed, false, path);
                    }
                }
            }
            (Some("element"), Some(name)) => {
                if let Some(shape) = element_shape(name, attributes) {
                    path.extend(here * shape);
                }
                for child in node["children"].as_array().into_iter().flatten() {
                    self.collect(child, here, false, path);
                }
            }
            _ => {}
        }
    }

    /// `url(#id)`'s shapes, as one path in the referring element's space.
    fn clip_shape(&self, reference: &str) -> Option<BezPath> {
        let id = reference.strip_prefix("url(#")?.strip_suffix(')')?;
        let node = self.ids.get(id)?;
        let mut path = BezPath::new();
        collect_shapes(node, Affine::IDENTITY, &mut path);
        (!path.elements().is_empty()).then_some(path)
    }
}

/// Every shape under `node`, transformed, appended to `path`.
fn collect_shapes(node: &Value, at: Affine, path: &mut BezPath) {
    let attributes = &node["attributes"];
    let here = at
        * attributes
            .get("transform")
            .and_then(Value::as_str)
            .map_or(Affine::IDENTITY, transform);
    if let Some(name) = node["name"].as_str()
        && let Some(shape) = element_shape(name, attributes)
    {
        path.extend(here * shape);
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            collect_shapes(child, here, path);
        }
    }
}

/// Every element with an `id` under `nodes`.
fn index_ids<'a>(nodes: &'a [Value], ids: &mut HashMap<&'a str, &'a Value>) {
    for node in nodes {
        if let Some(id) = node["attributes"].get("id").and_then(Value::as_str) {
            ids.insert(id, node);
        }
        if let Some(children) = node["children"].as_array() {
            index_ids(children, ids);
        }
    }
}

fn attribute_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(text) => text.trim().trim_end_matches("px").parse().ok(),
        _ => None,
    }
}

/// A drawable element's outline. `None` for one that draws nothing here.
fn element_shape(name: &str, attributes: &Value) -> Option<BezPath> {
    let n = |key: &str| attributes.get(key).and_then(attribute_number);
    match name {
        "path" => BezPath::from_svg(attributes.get("d")?.as_str()?).ok(),
        "circle" => Some(
            Circle::new((n("cx").unwrap_or(0.0), n("cy").unwrap_or(0.0)), n("r")?).to_path(0.1),
        ),
        "ellipse" => Some(
            Ellipse::new(
                (n("cx").unwrap_or(0.0), n("cy").unwrap_or(0.0)),
                (n("rx")?, n("ry")?),
                0.0,
            )
            .to_path(0.1),
        ),
        "rect" => {
            let (x, y) = (n("x").unwrap_or(0.0), n("y").unwrap_or(0.0));
            let rect = Rect::new(x, y, x + n("width")?, y + n("height")?);
            let radius = n("rx").or_else(|| n("ry")).unwrap_or(0.0);
            Some(RoundedRect::from_rect(rect, radius).to_path(0.1))
        }
        _ => None,
    }
}

/// An SVG `transform` list: `translate`, `rotate`, `scale` and `matrix`.
fn transform(text: &str) -> Affine {
    let mut result = Affine::IDENTITY;
    for part in text.split(')') {
        let Some((name, arguments)) = part.split_once('(') else {
            continue;
        };
        let values: Vec<f64> = arguments
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|token| !token.is_empty())
            .filter_map(|token| token.parse().ok())
            .collect();
        let step = match (name.trim(), values.as_slice()) {
            ("translate", [x]) => Affine::translate((*x, 0.0)),
            ("translate", [x, y, ..]) => Affine::translate((*x, *y)),
            ("scale", [s]) => Affine::scale(*s),
            ("scale", [x, y, ..]) => Affine::scale_non_uniform(*x, *y),
            ("rotate", [a]) => Affine::rotate(a.to_radians()),
            ("rotate", [a, cx, cy, ..]) => {
                Affine::translate((*cx, *cy))
                    * Affine::rotate(a.to_radians())
                    * Affine::translate((-cx, -cy))
            }
            ("matrix", [a, b, c, d, e, f]) => Affine::new([*a, *b, *c, *d, *e, *f]),
            _ => Affine::IDENTITY,
        };
        result *= step;
    }
    result
}

/// A still styled face, encoded once in its own canvas coordinates so painting
/// it on every frame is a scene append rather than a JSON and SVG walk.
struct StillFace {
    background: Option<Color>,
    width: f64,
    height: f64,
    scene: Scene,
}

/// Pre-parsed display list for an animated styled face so 60 fps motion frames
/// only evaluate CSS keyframes and emit already-parsed paths.
struct MovingFace {
    width: f64,
    height: f64,
    root_opacity: f32,
    nodes: Vec<CompiledNode>,
}

struct CompiledNode {
    transform: Affine,
    class: Option<String>,
    bounds: Option<Rect>,
    own_opacity: f32,
    clip: Option<BezPath>,
    kind: CompiledKind,
}

enum CompiledKind {
    Group(Vec<CompiledNode>),
    Shape { shape: BezPath, paint: Paint },
}

fn paint_shape_with_opacity(
    scene: &mut Scene,
    at: Affine,
    shape: &BezPath,
    paint: &Paint,
    opacity: f32,
) {
    let fade = |color: Color, alpha: f32| color.multiply_alpha(alpha * opacity);
    if let Some(fill) = paint.fill {
        let rule = if paint.even_odd {
            Fill::EvenOdd
        } else {
            Fill::NonZero
        };
        scene.fill(rule, at, fade(fill, paint.fill_opacity), None, shape);
    }
    if let Some(stroke) = paint.stroke
        && paint.stroke_width > 0.0
    {
        let style = Stroke::new(paint.stroke_width)
            .with_caps(paint.cap)
            .with_join(paint.join);
        scene.stroke(&style, at, fade(stroke, paint.stroke_opacity), None, shape);
    }
}

fn canvas_size(definition: &Value) -> (f64, f64) {
    let canvas = &definition["canvas"];
    (
        canvas["width"].as_f64().unwrap_or(100.0).max(1.0),
        canvas["height"].as_f64().unwrap_or(100.0).max(1.0),
    )
}

fn fit_transform(at: Affine, size: f64, width: f64, height: f64) -> Affine {
    let fit = size / width.max(height);
    at * Affine::translate(((size - width * fit) * 0.5, (size - height * fit) * 0.5))
        * Affine::scale(fit)
}

fn slot(style: usize, face: u8) -> Option<usize> {
    (style < STYLES.len() && face < FACES_PER_STYLE)
        .then(|| style * usize::from(FACES_PER_STYLE) + usize::from(face))
}

fn background_from(definition: &Value, chosen: &Chosen<'_>) -> Option<Color> {
    let choices = definition["colors"]["background"]["values"]
        .as_array()
        .map_or(0, Vec::len);
    if choices < 2 {
        return None;
    }
    chosen.colors.get("background").copied()
}

fn build_still_face(style: usize, face: u8) -> Option<StillFace> {
    let definition = definition(style)?;
    let chosen = choose(style, face, definition, false);
    let background = background_from(definition, &chosen);
    let (width, height) = canvas_size(definition);
    let elements = definition["canvas"]["elements"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut ids = HashMap::new();
    index_ids(elements, &mut ids);
    for (elements, _) in chosen.components.values() {
        index_ids(elements, &mut ids);
    }
    let painter = Painter {
        chosen: &chosen,
        ids,
        motion: None,
    };
    let root = painter.inherit(&definition["attributes"], &Paint::default());
    let mut scene = Scene::new();
    painter.draw_all(&mut scene, Affine::IDENTITY, elements, &root);
    Some(StillFace {
        background,
        width,
        height,
        scene,
    })
}

fn still_face(style: usize, face: u8) -> Option<&'static StillFace> {
    static STILL: [OnceLock<Option<StillFace>>; STYLED_FACES as usize] =
        [const { OnceLock::new() }; STYLED_FACES as usize];
    let index = slot(style, face)?;
    STILL[index]
        .get_or_init(|| build_still_face(style, face))
        .as_ref()
}

fn compile_nodes(painter: &Painter<'_>, nodes: &[Value], outer: &Paint) -> Vec<CompiledNode> {
    nodes
        .iter()
        .filter_map(|node| compile_node(painter, node, outer))
        .collect()
}

fn compile_node(painter: &Painter<'_>, node: &Value, outer: &Paint) -> Option<CompiledNode> {
    let attributes = &node["attributes"];
    let transform = attributes
        .get("transform")
        .and_then(Value::as_str)
        .map_or(Affine::IDENTITY, transform);
    let own_opacity = attributes
        .get("opacity")
        .and_then(attribute_number)
        .map_or(1.0, |v| v as f32);
    let paint = painter.inherit(attributes, outer);
    let class = attributes
        .get("class")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let bounds = class.as_ref().and_then(|_| painter.bounds(node));
    let clip = ["clip-path", "mask"]
        .into_iter()
        .filter_map(|key| attributes.get(key).and_then(Value::as_str))
        .find_map(|reference| painter.clip_shape(reference));
    let kind = match (node["type"].as_str(), node["name"].as_str()) {
        (Some("component"), Some(name)) => {
            let (elements, placed) = painter.chosen.components.get(name)?;
            let children = compile_nodes(painter, elements, &paint);
            if *placed == Affine::IDENTITY {
                CompiledKind::Group(children)
            } else {
                CompiledKind::Group(vec![CompiledNode {
                    transform: *placed,
                    class: None,
                    bounds: None,
                    own_opacity: 1.0,
                    clip: None,
                    kind: CompiledKind::Group(children),
                }])
            }
        }
        (Some("element"), Some("g")) => {
            let children = node["children"]
                .as_array()
                .map(|children| compile_nodes(painter, children, &paint))
                .unwrap_or_default();
            CompiledKind::Group(children)
        }
        (Some("element"), Some(name)) => {
            let shape = element_shape(name, attributes)?;
            CompiledKind::Shape { shape, paint }
        }
        _ => return None,
    };
    Some(CompiledNode {
        transform,
        class,
        bounds,
        own_opacity,
        clip,
        kind,
    })
}

fn build_moving_face(style: usize, face: u8) -> Option<MovingFace> {
    let definition = definition(style)?;
    let chosen = choose(style, face, definition, true);
    let (width, height) = canvas_size(definition);
    let elements = definition["canvas"]["elements"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut ids = HashMap::new();
    index_ids(elements, &mut ids);
    for (elements, _) in chosen.components.values() {
        index_ids(elements, &mut ids);
    }
    let painter = Painter {
        chosen: &chosen,
        ids,
        motion: None,
    };
    let root = painter.inherit(&definition["attributes"], &Paint::default());
    let nodes = compile_nodes(&painter, elements, &root);
    Some(MovingFace {
        width,
        height,
        root_opacity: root.opacity,
        nodes,
    })
}

fn moving_face(style: usize, face: u8) -> Option<&'static MovingFace> {
    static MOVING: [OnceLock<Option<MovingFace>>; STYLED_FACES as usize] =
        [const { OnceLock::new() }; STYLED_FACES as usize];
    let index = slot(style, face)?;
    MOVING[index]
        .get_or_init(|| build_moving_face(style, face))
        .as_ref()
}

fn draw_compiled(
    scene: &mut Scene,
    at: Affine,
    nodes: &[CompiledNode],
    outer_opacity: f32,
    motion: &super::motion::Motion,
    elapsed: f64,
) {
    for node in nodes {
        let mut here = at * node.transform;
        let mut opacity = outer_opacity * node.own_opacity;
        if let Some(class) = node.class.as_deref() {
            let moved = motion.moved(class, elapsed, || node.bounds);
            if let Some(transform) = moved.transform {
                here *= transform;
            }
            if let Some(moved_opacity) = moved.opacity {
                opacity = outer_opacity * moved_opacity as f32;
            }
        }
        if let Some(clip) = &node.clip {
            scene.push_clip_layer(Fill::NonZero, here, clip);
        }
        match &node.kind {
            CompiledKind::Group(children) => {
                draw_compiled(scene, here, children, opacity, motion, elapsed);
            }
            CompiledKind::Shape { shape, paint } => {
                paint_shape_with_opacity(scene, here, shape, paint, opacity);
            }
        }
        if node.clip.is_some() {
            scene.pop_layer();
        }
    }
}

/// The style a styled face belongs to, and its number within it.
pub fn split(styled: u16) -> Option<(usize, u8)> {
    (styled < STYLED_FACES).then(|| {
        (
            usize::from(styled / u16::from(FACES_PER_STYLE)),
            (styled % u16::from(FACES_PER_STYLE)) as u8,
        )
    })
}

/// The style's own background for face `face`, when its definition offers
/// a choice of them; the caller otherwise lays the theme's tone under it.
/// A style with a single background (Lorelei Neutral's white, Marbles'
/// paper) takes the tone instead: one fixed light tile would vanish on a
/// light page and glare on a dark one, and would make every face alike.
pub fn background(style: usize, face: u8) -> Option<Color> {
    if slot(style, face).is_some() {
        return still_face(style, face)?.background;
    }
    let definition = definition(style)?;
    let chosen = choose(style, face, definition, false);
    background_from(definition, &chosen)
}

/// **Draw face `face` of style `style`** filling the square `size` at `at`
/// (the caller has laid the tile and clipped to it), `elapsed_ms` into its
/// motion while it moves — `None` draws it still.
pub fn draw(
    scene: &mut Scene,
    at: Affine,
    size: f64,
    style: usize,
    face: u8,
    elapsed_ms: Option<u64>,
) {
    let motion = motion(style);
    let moving = elapsed_ms.filter(|_| !motion.is_empty());
    if slot(style, face).is_some() {
        if let Some(elapsed) = moving {
            let Some(compiled) = moving_face(style, face) else {
                return;
            };
            let placed = fit_transform(at, size, compiled.width, compiled.height);
            draw_compiled(
                scene,
                placed,
                &compiled.nodes,
                compiled.root_opacity,
                motion,
                elapsed as f64,
            );
        } else {
            let Some(cached) = still_face(style, face) else {
                return;
            };
            let placed = fit_transform(at, size, cached.width, cached.height);
            scene.append(&cached.scene, Some(placed));
        }
        return;
    }
    draw_uncached(scene, at, size, style, face, moving.map(|e| (motion, e)));
}

fn draw_uncached(
    scene: &mut Scene,
    at: Affine,
    size: f64,
    style: usize,
    face: u8,
    moving: Option<(&super::motion::Motion, u64)>,
) {
    let Some(definition) = definition(style) else {
        return;
    };
    let chosen = choose(style, face, definition, moving.is_some());
    let (w, h) = canvas_size(definition);
    let placed = fit_transform(at, size, w, h);
    let elements = definition["canvas"]["elements"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut ids = HashMap::new();
    index_ids(elements, &mut ids);
    for (elements, _) in chosen.components.values() {
        index_ids(elements, &mut ids);
    }
    let painter = Painter {
        chosen: &chosen,
        ids,
        motion: moving.map(|(motion, elapsed)| (motion, elapsed as f64)),
    };
    let root = painter.inherit(&definition["attributes"], &Paint::default());
    painter.draw_all(scene, placed, elements, &root);
}

#[cfg(test)]
mod tests;
