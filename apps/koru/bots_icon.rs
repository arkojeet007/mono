// SPDX-License-Identifier: MPL-2.0
//! Build the standalone window's icon from the same CC0 DiceBear Voxel Bot
//! as the face picker. Crop to the head for legibility at taskbar sizes.
use image::codecs::ico::{IcoEncoder, IcoFrame};
use kurbo::{Affine, BezPath, Shape};
use serde_json::Value;
use std::path::PathBuf;

pub fn build() -> PathBuf {
    const SOURCE: &str = "../../crates/koru-draw/assets/dicebear/voxel-bot.json";
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rerun-if-changed=bots_icon.rs");
    let data: Value = serde_json::from_slice(&std::fs::read(SOURCE).unwrap()).unwrap();
    let group = |nodes: &Value, class: &str| {
        nodes
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["attributes"]["class"] == class)
            .unwrap()["children"]
            .clone()
    };
    let upper = group(&data["canvas"]["elements"], "vb-upper");
    let head = group(&upper, "vb-head");
    let mut layers = Vec::new();
    for (elements, origin) in [
        (&head, (0., 0.)),
        (
            &data["components"]["eyes"]["variants"]["round"]["elements"],
            (29., 44.),
        ),
        (
            &data["components"]["mouth"]["variants"]["smile"]["elements"],
            (29., 64.),
        ),
        (
            &data["components"]["top"]["variants"]["antenna"]["elements"],
            (0., 0.),
        ),
    ] {
        for part in elements
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["name"] == "path")
        {
            let attr = &part["attributes"];
            let path =
                Affine::translate(origin) * BezPath::from_svg(attr["d"].as_str().unwrap()).unwrap();
            let fill = &attr["fill"];
            let color = match fill["name"].as_str().or(fill.as_str()).unwrap() {
                "body" => [99., 230., 190.],
                "accent" => [47., 59., 76.],
                "screen" => [22., 26., 33.],
                "glow" => [255., 212., 59.],
                "#ffffff" => [255.; 3],
                "#000000" => [0.; 3],
                other => panic!("Unknown Voxel Bot color {other}"),
            };
            let alpha = attr["fill-opacity"]
                .as_str()
                .unwrap_or("1")
                .parse::<f64>()
                .unwrap();
            layers.push((path, color, alpha));
        }
    }
    let frames: Vec<_> = [16, 20, 24, 32, 40, 48, 64, 128, 256]
        .into_iter()
        .map(|size| {
            let scale = 80. / (size * 2) as f64;
            let pixels = image::RgbaImage::from_fn(size * 2, size * 2, |x, y| {
                let point = (
                    (x as f64 + 0.5) * scale + 23.,
                    (y as f64 + 0.5) * scale + 1.5,
                );
                let mut out = [0; 4];
                for (path, color, alpha) in &layers {
                    if path.contains(point.into()) {
                        for i in 0..3 {
                            out[i] =
                                (color[i] * alpha + out[i] as f64 * (1. - alpha)).round() as u8;
                        }
                        out[3] = 255;
                    }
                }
                image::Rgba(out)
            });
            let icon =
                image::imageops::resize(&pixels, size, size, image::imageops::FilterType::Triangle);
            IcoFrame::as_png(&icon, size, size, image::ExtendedColorType::Rgba8).unwrap()
        })
        .collect();
    let mut bytes = Vec::new();
    IcoEncoder::new(&mut bytes).encode_images(&frames).unwrap();
    let target = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("bots.ico");
    if std::fs::read(&target).as_deref().ok() != Some(&bytes) {
        std::fs::write(&target, bytes).unwrap();
    }
    target
}
