// SPDX-License-Identifier: MPL-2.0

//! Opt-in real-font probe. Build release, then run while other probes/builds are idle.
//! --check-only skips measurements. Clipboard retrieval and GPU submission are excluded.
//! --large KIB LINES measures files up to KIB KiB and LINES lines instead, to
//! choose an edit limit: typing in the largest must still fit a frame.
//! Allocation figures count live Rust requests, not RSS or native font memory.

use koru_draw::{geometry::Rect, text::TextEngine, theme};
use koru_ui::text_field::BlockTextArea as TextArea;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// The shipped edit limit, `koru_api_wire::directory_roots::MAX_TEXT_*`
/// (this crate does not depend on the wire crate).
const MAX_BYTES: usize = 1024 * 1024;
const MAX_LINES: usize = 20_000;
static LIMITS: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
/// The edit limit under test: the shipped one, or `--large`'s.
fn limits() -> (usize, usize) {
    *LIMITS.get_or_init(|| {
        let args: Vec<String> = std::env::args().collect();
        match args.iter().position(|arg| arg == "--large") {
            Some(i) => (
                args[i + 1].parse::<usize>().expect("--large KIB") * 1024,
                args[i + 2].parse().expect("--large KIB LINES"),
            ),
            None => (MAX_BYTES, MAX_LINES),
        }
    })
}
const SAMPLES: usize = 20;
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);
struct CountingAllocator;

fn allocated(bytes: usize) {
    let live = LIVE_BYTES.fetch_add(bytes, Relaxed) + bytes;
    PEAK_BYTES.fetch_max(live, Relaxed);
}

// Delegate the exact pointer/layout contract to System; atomic bookkeeping
// cannot recursively allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            allocated(layout.size());
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            allocated(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        LIVE_BYTES.fetch_sub(layout.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let resized = unsafe { System.realloc(p, layout, size) };
        if !resized.is_null() {
            if size >= layout.size() {
                allocated(size - layout.size());
            } else {
                LIVE_BYTES.fetch_sub(layout.size() - size, Relaxed);
            }
        }
        resized
    }
}
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn lines(text: &str) -> usize {
    let mut count = 1;
    let mut previous_cr = false;
    for c in text.chars() {
        match c {
            '\r' | '\u{000b}' | '\u{000c}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => count += 1,
            '\n' if !previous_cr => count += 1,
            _ => {}
        }
        previous_cr = c == '\r';
    }
    count
}

fn area(engine: &mut TextEngine) -> TextArea {
    let mut area = TextArea::new(engine, theme::role::body());
    // Include FileText's bounded candidate allocation/line scan without creating
    // a UI -> workspace-host dependency cycle. Exact adapter tests live there.
    area.set_edit_validator(Some(Box::new(|current, range, replacement| {
        let bytes = current.len() - range.len() + replacement.len();
        if bytes > limits().0 || replacement.contains('\0') {
            return false;
        }
        let mut candidate = String::with_capacity(bytes);
        candidate.push_str(&current[..range.start]);
        candidate.push_str(replacement);
        candidate.push_str(&current[range.end..]);
        lines(&candidate) <= limits().1
    })));
    area
}

fn draw(area: &mut TextArea, engine: &mut TextEngine) {
    let mut scene = Scene::new();
    area.draw(
        &mut scene,
        Affine::IDENTITY,
        engine,
        Rect::new(0.0, 0.0, 800.0, 600.0),
        None,
        true,
    );
}
fn key(area: &mut TextArea, engine: &mut TextEngine, named: NamedKey) {
    area.key(engine, &Key::Named(named), None, koru_keys::NONE);
}
fn undo(area: &mut TextArea, engine: &mut TextEngine, redo: bool) {
    area.key(
        engine,
        &Key::Character("z".into()),
        Some("z"),
        if redo {
            koru_keys::PRIMARY | ModifiersState::SHIFT
        } else {
            koru_keys::PRIMARY
        },
    );
}

fn correctness(engine: &mut TextEngine) {
    scrolling_and_geometry(engine);
    let mut area = area(engine);
    let mut heights = Vec::new();
    for separator in ["\n", "\r\n", "\r"] {
        let text = format!("first{separator}second");
        area.set_text(engine, &text);
        assert_eq!(area.raw_text(), text);
        heights.push(area.desired_height(engine, 800.0, 20.0, 1, 10_000));
        let at = text.find("second").unwrap();
        assert!(area.select_byte_range(engine, at, at + 1));
        assert!(area.insert_text(engine, "S"));
        assert_eq!(area.raw_text(), text.replace("second", "Second"));
        key(&mut area, engine, NamedKey::Backspace);
        assert_eq!(area.raw_text(), text.replace("second", "econd"));
    }
    assert!(
        heights.windows(2).all(|h| h[0] == h[1]),
        "separator layout: {heights:?}"
    );
    area.set_text(engine, "a\r\nb");
    area.select_byte_range(engine, 3, 3);
    key(&mut area, engine, NamedKey::Backspace);
    assert_eq!(area.raw_text(), "ab");
    undo(&mut area, engine, false);
    assert_eq!(area.raw_text(), "a\r\nb");
    assert_eq!(area.caret(), 3);
    key(&mut area, engine, NamedKey::ArrowLeft);
    assert_eq!(area.caret(), 1);
    key(&mut area, engine, NamedKey::Delete);
    assert_eq!(area.raw_text(), "ab");
    let mixed = "a\r\nb\nc\rd";
    area.set_text(engine, mixed);
    area.select_byte_range(engine, 3, 4);
    assert!(area.begin_composition(engine));
    area.update_composition(engine, "\u{6f22}");
    assert_eq!(area.raw_text(), mixed);
    area.commit_composition(engine, "\u{6f22}\u{5b57}");
    assert_eq!(area.raw_text(), "a\r\n\u{6f22}\u{5b57}\nc\rd");
    undo(&mut area, engine, false);
    assert_eq!(area.raw_text(), mixed);
    undo(&mut area, engine, true);
    assert_eq!(area.raw_text(), "a\r\n\u{6f22}\u{5b57}\nc\rd");
    area.set_text(engine, &"a".repeat(10_000));
    assert!(area.desired_height(engine, 800.0, 20.0, 1, 10_000) > 100.0);
    for separator in [
        '\n', '\r', '\u{000b}', '\u{000c}', '\u{0085}', '\u{2028}', '\u{2029}',
    ] {
        area.set_text(engine, "");
        assert!(!area.insert_text(engine, &separator.to_string().repeat(MAX_LINES)));
        assert_eq!(area.raw_text(), "", "over-line paste must not mutate text");
    }
    println!(
        "Correctness passed: line endings, atomic edits, mixed IME/undo/redo, wrapping, hard-break caps."
    );
    composition_paint_scope(engine);
}

fn scrolling_and_geometry(engine: &mut TextEngine) {
    let mut area = area(engine);
    let text = "some text on a line\r\n".repeat(500);
    area.set_text(engine, &text);
    area.select_byte_range(engine, 0, 0);
    draw(&mut area, engine);
    let viewport = Rect::new(0.0, 0.0, 800.0, 600.0);
    let top = area.layout_origin(viewport);
    area.scroll_by(400.0);
    draw(&mut area, engine);
    let scrolled = area.layout_origin(viewport);
    assert_eq!(scrolled.1, top.1 - 400.0);
    draw(&mut area, engine);
    assert_eq!(
        area.layout_origin(viewport),
        scrolled,
        "idle redraw must not undo manual scrolling"
    );
    key(&mut area, engine, NamedKey::ArrowDown);
    draw(&mut area, engine);
    assert!(
        area.layout_origin(viewport).1 > scrolled.1,
        "navigation reveals the caret"
    );
    area.scroll_by(400.0);
    draw(&mut area, engine);
    assert!(area.insert_text(engine, "typed"));
    draw(&mut area, engine);
    assert!(
        area.layout_origin(viewport).1 > scrolled.1,
        "an edit reveals the caret"
    );
    let end = area.raw_text().len();
    area.select_byte_range(engine, end, end);
    assert!(area.begin_composition(engine));
    area.update_composition(engine, "\u{6f22}\u{5b57}");
    let mut scene = Scene::new();
    let shifted = Rect::new(30.0, 90.0, 800.0, 600.0);
    area.draw(&mut scene, Affine::IDENTITY, engine, shifted, None, true);
    let run = area.composition_rect_in(shifted).unwrap();
    assert!(run.x >= shifted.x && run.y >= shifted.y);
    assert!(run.x + run.w <= shifted.x + shifted.w && run.y + run.h <= shifted.y + shifted.h);
    assert!(
        run.h > 0.0 && run.w > 0.0,
        "visible composition has real bounds"
    );
    let displayed = area.visible_text();
    assert!(displayed.ends_with("\u{6f22}\u{5b57}"));
    assert!(!area.raw_text().ends_with("\u{6f22}\u{5b57}"));
    area.cancel_composition(engine);
    println!(
        "Scroll/geometry passed: manual scrolling survives redraw; edit/navigation reveal; IME respects viewport origin."
    );
}

fn composition_paint_scope(engine: &mut TextEngine) {
    fn glyphs(engine: &mut TextEngine, count: usize, whole_preedit: bool) -> usize {
        let text = "same line of text\n".repeat(count);
        let mut area = area(engine);
        if whole_preedit {
            assert!(area.begin_composition(engine));
            area.update_composition(engine, &text);
        } else {
            area.set_text(engine, &text);
            area.select_byte_range(engine, 0, 1);
            assert!(area.begin_composition(engine));
            area.update_composition(engine, "S");
        }
        let mut scene = Scene::new();
        area.draw(
            &mut scene,
            Affine::IDENTITY,
            engine,
            Rect::new(0.0, 0.0, 800.0, 100.0),
            None,
            true,
        );
        scene.encoding().resources.glyphs.len()
    }
    let short = glyphs(engine, 16, false);
    let long = glyphs(engine, 1_600, false);
    assert!(short > 0);
    assert_eq!(
        short, long,
        "a one-character preedit must not paint offscreen file glyphs"
    );
    let short_multiline = glyphs(engine, 16, true);
    let long_multiline = glyphs(engine, 1_600, true);
    assert!(short_multiline > 0 && long_multiline <= short_multiline * 2);
    assert!(
        long_multiline < 2_000,
        "offscreen preedit spans must not repaint the file"
    );
    println!(
        "Composition paint scope: short/long one-character={short}/{long} glyphs; multiline={short_multiline}/{long_multiline} glyphs."
    );
}

struct Fixture {
    name: String,
    text: String,
    a: &'static str,
    b: &'static str,
}
fn fixtures() -> Vec<Fixture> {
    let ascii = format!("{}abc\n", "word ".repeat(12));
    assert_eq!(ascii.len(), 64);
    let dense = "\u{00e9}\u{1f600}\u{6f22}\u{5b57}";
    let combining = "e\u{0301} a\u{030a} \u{0928}\u{092e}\u{0938}\u{094d}\u{0924}\u{0947} \u{0627}\u{0644}\u{0639}\u{0631}\u{0628}\u{064a}\u{0629} \u{65e5}\u{672c}\u{8a9e} ";
    let mut fixtures = Vec::new();
    for kib in [64, 256, MAX_BYTES / 1024] {
        fixtures.push(Fixture {
            name: format!("{kib}KiB ASCII lines"),
            text: ascii.repeat(kib * 1024 / ascii.len()),
            a: "w",
            b: "W",
        });
        fixtures.push(Fixture {
            name: format!("{kib}KiB dense Unicode"),
            text: dense.repeat(kib * 1024 / dense.len()),
            a: "\u{00e9}",
            b: "\u{00e8}",
        });
        fixtures.push(Fixture {
            name: format!("{kib}KiB combining/scripts"),
            text: combining.repeat(kib * 1024 / combining.len()),
            a: "e\u{0301}",
            b: "o\u{0301}",
        });
    }
    fixtures.extend([
        Fixture {
            name: format!("{MAX_LINES} logical lines"),
            text: format!(
                "{}last",
                "a short line of plain text\r\n".repeat(MAX_LINES - 1)
            ),
            a: "a",
            b: "b",
        },
        Fixture {
            name: format!("{}KiB unbroken line", MAX_BYTES / 1024),
            text: "a".repeat(MAX_BYTES),
            a: "a",
            b: "b",
        },
        Fixture {
            name: "mixed CRLF/LF/CR".into(),
            text: "first\r\nsecond\nthird\rfourth ".repeat(600),
            a: "f",
            b: "F",
        },
        Fixture {
            name: "8KiB dense visible baseline".into(),
            text: dense.repeat(8 * 1024 / dense.len()),
            a: "\u{00e9}",
            b: "\u{00e8}",
        },
    ]);
    fixtures
}

fn milliseconds(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1_000.0
}
fn report(label: &str, samples: &mut [f64]) {
    samples.sort_by(f64::total_cmp);
    let p95 = (samples.len() * 95).div_ceil(100) - 1;
    println!(
        "  {label}: p50={:.3}ms p95={:.3}ms max={:.3}ms",
        samples[samples.len() / 2],
        samples[p95],
        samples[samples.len() - 1]
    );
}

fn benchmark(engine: &mut TextEngine, fixture: &Fixture) {
    assert!(fixture.text.len() <= limits().0 && lines(&fixture.text) <= limits().1);
    assert_eq!(fixture.a.len(), fixture.b.len());
    assert_ne!(fixture.a, fixture.b);
    assert!(fixture.text.starts_with(fixture.a));
    let mut area = area(engine);
    let opened = Instant::now();
    area.set_text(engine, &fixture.text);
    draw(&mut area, engine); // Establish actual paint width before sampling.
    println!(
        "{}: bytes={} lines={} warm-open+draw={:.3}ms",
        fixture.name,
        fixture.text.len(),
        lines(&fixture.text),
        milliseconds(opened)
    );
    let mut edit = Vec::with_capacity(SAMPLES);
    let mut paint = Vec::with_capacity(SAMPLES);
    let mut frame = Vec::with_capacity(SAMPLES);
    for sample in 0..SAMPLES {
        let replacement = if sample % 2 == 0 {
            fixture.b
        } else {
            fixture.a
        };
        assert_ne!(&area.raw_text()[..replacement.len()], replacement);
        assert!(area.select_byte_range(engine, 0, replacement.len()));
        let began = Instant::now();
        area.key(
            engine,
            &Key::Character(replacement.into()),
            Some(replacement),
            koru_keys::NONE,
        );
        assert!(!area.take_edit_rejected());
        edit.push(milliseconds(began));
        let painted = Instant::now();
        draw(&mut area, engine);
        paint.push(milliseconds(painted));
        frame.push(milliseconds(began));
        assert!(area.raw_text().starts_with(replacement));
        assert_eq!(area.raw_text().len(), fixture.text.len());
    }
    report("genuine prefix edit/layout", &mut edit);
    report("visible paint", &mut paint);
    report("typing frame", &mut frame);

    // A full selected replacement exercises paste budgeting and its undo step,
    // without touching the user's system clipboard.
    let mut alternate = fixture.text.clone();
    alternate.replace_range(..fixture.a.len(), fixture.b);
    let mut paste = Vec::with_capacity(SAMPLES);
    area.set_text(engine, &fixture.text);
    for sample in 0..SAMPLES {
        let replacement = if sample % 2 == 0 {
            alternate.as_str()
        } else {
            fixture.text.as_str()
        };
        assert_ne!(area.raw_text(), replacement);
        assert!(area.select_byte_range(engine, 0, area.raw_text().len()));
        let began = Instant::now();
        assert!(area.insert_text(engine, replacement));
        draw(&mut area, engine);
        paste.push(milliseconds(began));
        assert_eq!(area.raw_text(), replacement);
    }
    report("full-buffer plain-paste frame", &mut paste);

    let mut provisional = Vec::with_capacity(SAMPLES);
    let mut commit = Vec::with_capacity(SAMPLES);
    area.set_text(engine, &fixture.text);
    for sample in 0..SAMPLES {
        let replacement = if sample % 2 == 0 {
            fixture.b
        } else {
            fixture.a
        };
        let original = if sample % 2 == 0 {
            fixture.a
        } else {
            fixture.b
        };
        assert!(area.raw_text().starts_with(original));
        assert!(area.select_byte_range(engine, 0, replacement.len()));
        let began = Instant::now();
        assert!(area.begin_composition(engine));
        area.update_composition(engine, replacement);
        assert!(
            area.raw_text().starts_with(original),
            "preedit is never authored"
        );
        draw(&mut area, engine);
        provisional.push(milliseconds(began));
        let began = Instant::now();
        area.commit_composition(engine, replacement);
        draw(&mut area, engine);
        commit.push(milliseconds(began));
        assert!(area.raw_text().starts_with(replacement));
    }
    report("IME provisional frame", &mut provisional);
    report("IME commit frame", &mut commit);
}

fn undo_memory(engine: &mut TextEngine) {
    let mut area = area(engine);
    let mut initial = "a".repeat(MAX_BYTES);
    initial.replace_range(..8, "00000000");
    area.set_text(engine, &initial);
    draw(&mut area, engine);
    let before = LIVE_BYTES.load(Relaxed);
    PEAK_BYTES.store(before, Relaxed);
    for state in 1..=129 {
        let prefix = format!("{state:08x}");
        assert!(area.select_byte_range(engine, 0, 8));
        assert!(area.insert_text(engine, &prefix));
        assert!(area.raw_text().starts_with(&prefix));
        assert_eq!(area.raw_text().len(), MAX_BYTES);
    }
    let retained = LIVE_BYTES.load(Relaxed);
    let peak = PEAK_BYTES.load(Relaxed);
    for state in (1..=128).rev() {
        undo(&mut area, engine, false);
        assert_eq!(&area.raw_text()[..8], format!("{state:08x}"));
    }
    undo(&mut area, engine, false);
    assert_eq!(
        &area.raw_text()[..8],
        "00000001",
        "oldest state must be evicted"
    );
    for state in 2..=129 {
        undo(&mut area, engine, true);
        assert_eq!(&area.raw_text()[..8], format!("{state:08x}"));
    }
    println!(
        "Undo: verified 128 distinct states of a {}KiB file across undo+redo; whole-text payload they would take={}B; live Rust allocation increase={}B; peak increase={}B; after undo+redo increase={}B",
        MAX_BYTES / 1024,
        128 * MAX_BYTES,
        retained.saturating_sub(before),
        peak.saturating_sub(before),
        LIVE_BYTES.load(Relaxed).saturating_sub(before)
    );
}

/// Files toward `--large`'s limit: prose-length lines, the shape of a long
/// Markdown document, at a quarter, a half and all of it; and its line count
/// in short lines.
fn large_fixtures() -> Vec<Fixture> {
    let (bytes, max_lines) = limits();
    let prose = format!("{}end\n", "Koru keeps the file the truth. ".repeat(3));
    let mut out: Vec<Fixture> = [4, 2, 1]
        .into_iter()
        .map(|part| {
            let size = bytes / part;
            let count = (size / prose.len()).min(max_lines - 1);
            Fixture {
                name: format!("{}KiB prose lines", count * prose.len() / 1024),
                text: prose.repeat(count),
                a: "K",
                b: "k",
            }
        })
        .collect();
    let short = "a short line of plain text\n";
    let count = (max_lines - 1).min(bytes / short.len());
    out.push(Fixture {
        name: format!("{} logical lines", count + 1),
        text: format!("{}last", short.repeat(count)),
        a: "a",
        b: "b",
    });
    out
}

fn main() {
    let mut engine = TextEngine::new();
    if std::env::args().any(|arg| arg == "--paint-only") {
        shared_paint(&mut engine);
        return;
    }
    // The correctness checks are the shipped limit's; `--large` measures
    // another one.
    if !std::env::args().any(|arg| arg == "--large") {
        correctness(&mut engine);
    }
    if std::env::args().any(|arg| arg == "--check-only") {
        return;
    }
    println!(
        "Timings include allocation counters and bounded preflight; clipboard retrieval and GPU submission are excluded."
    );
    let fixtures = if std::env::args().any(|arg| arg == "--large") {
        large_fixtures()
    } else {
        fixtures()
    };
    for fixture in fixtures {
        benchmark(&mut engine, &fixture);
    }
    if !std::env::args().any(|arg| arg == "--large") {
        undo_memory(&mut engine);
    }
}

/// The same visible text through the longstanding shared painter, without any
/// TextArea, validator, history, selection or file adapter in the timed scope.
fn shared_paint(engine: &mut TextEngine) {
    for (name, unit) in [
        ("color emoji", "\u{00e9}\u{1f600}\u{6f22}\u{5b57}"),
        ("monochrome replacement", "\u{00e9}X\u{6f22}\u{5b57}"),
    ] {
        let text = format!("{}\n", unit.repeat(10)).repeat(20);
        let layout = engine.simple_layout(&text, theme::role::body());
        let mut full = Vec::new();
        let mut visible = Vec::new();
        let mut glyphs = None;
        for sample in 0..(SAMPLES + 2) {
            let mut scene = Scene::new();
            let began = Instant::now();
            koru_draw::scene::draw_layout(&mut scene, Affine::IDENTITY, &layout, 0.0, 0.0, None);
            let full_ms = milliseconds(began);
            let original = scene.encoding().resources.glyphs.len();
            let mut scene = Scene::new();
            let began = Instant::now();
            koru_draw::scene::draw_layout_visible(
                &mut scene,
                Affine::IDENTITY,
                &layout,
                0.0,
                0.0,
                None,
                0.0..layout.height(),
            );
            let visible_ms = milliseconds(began);
            assert_eq!(original, scene.encoding().resources.glyphs.len());
            glyphs = Some(original);
            if sample >= 2 {
                full.push(full_ms);
                visible.push(visible_ms);
            }
        }
        println!(
            "Shared-paint baseline {name}: {} glyphs, {} lines",
            glyphs.unwrap(),
            layout.len()
        );
        report("existing full painter", &mut full);
        report("visible painter, same lines", &mut visible);
    }
}
