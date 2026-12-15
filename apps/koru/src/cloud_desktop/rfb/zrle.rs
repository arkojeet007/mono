// SPDX-License-Identifier: MPL-2.0
//! RFC 6143 §7.7.6. The requested little-endian RGBX format makes CPIXEL RGB.
use super::{read, require};
use flate2::{Decompress, FlushDecompress, Status};
use std::io::{self, ErrorKind, Read};

const SIDE: usize = 64;
type Pixel = [u8; 4];

#[derive(Default)]
pub(super) struct Decoder {
    inflater: Option<Decompress>,
    wire: Vec<u8>,
    plain: Vec<u8>,
}

impl Decoder {
    pub(super) fn rectangle(
        &mut self,
        stream: &mut impl Read,
        target: &mut [u8],
        stride: usize,
        width: usize,
        height: usize,
    ) -> io::Result<usize> {
        // Dimensions have already been checked against the framebuffer.
        // Allow one RGB + run byte per pixel, plus the largest palette per tile.
        let tiles = width.div_ceil(SIDE) * height.div_ceil(SIDE);
        let limit = width * height * 4 + tiles * (1 + 127 * 3);
        let size = u32::from_be_bytes(read(stream)?) as usize;
        require(size > 0 && size <= limit + limit / 100 + 64)?;
        self.wire.resize(size, 0);
        stream.read_exact(&mut self.wire)?;
        let z = self.inflater.get_or_insert_with(|| Decompress::new(true));
        self.plain.resize(limit + 1, 0);
        let (start_in, start_out) = (z.total_in(), z.total_out());
        let mut used = 0;
        let mut written = 0;
        while used < size {
            let status = z
                .decompress(
                    &self.wire[used..],
                    &mut self.plain[written..],
                    FlushDecompress::Sync,
                )
                .map_err(|_| ErrorKind::InvalidData)?;
            let next = (
                (z.total_in() - start_in) as usize,
                (z.total_out() - start_out) as usize,
            );
            require(status != Status::StreamEnd && next != (used, written) && next.1 <= limit)?;
            (used, written) = next;
        }
        let mut data = &self.plain[..written];
        let mut pixels = [[0; 4]; SIDE * SIDE];
        for top in (0..height).step_by(SIDE) {
            for left in (0..width).step_by(SIDE) {
                let w = SIDE.min(width - left);
                let h = SIDE.min(height - top);
                let tile = &mut pixels[..w * h];
                decode_tile(&mut data, tile, w)?;
                for (y, row) in tile.chunks_exact(w).enumerate() {
                    let start = (top + y) * stride + left * 4;
                    target[start..start + w * 4].copy_from_slice(row.as_flattened());
                }
            }
        }
        require(data.is_empty())?;
        Ok(size + 4)
    }
}

fn pixel(data: &mut &[u8]) -> io::Result<Pixel> {
    let [r, g, b] = read(data)?;
    Ok([r, g, b, 255])
}

fn decode_tile(data: &mut &[u8], tile: &mut [Pixel], width: usize) -> io::Result<()> {
    let [kind] = read(data)?;
    require(matches!(kind, 0..=16 | 128 | 130..=255))?;
    let mut colors = [[0; 4]; 127];
    let palette = &mut colors[..usize::from(kind & 127)];
    for color in palette.iter_mut() {
        *color = pixel(data)?;
    }
    match kind {
        0 => {
            for p in tile {
                *p = pixel(data)?;
            }
        }
        1 => tile.fill(palette[0]),
        2..=16 => {
            let bits = if kind == 2 {
                1
            } else if kind <= 4 {
                2
            } else {
                4
            };
            // Each row starts at a byte boundary, most significant bits first.
            for row in tile.chunks_exact_mut(width) {
                for group in row.chunks_mut(8 / bits) {
                    let [mut packed] = read(data)?;
                    for p in group {
                        let index = usize::from(packed >> (8 - bits));
                        *p = *palette.get(index).ok_or(ErrorKind::InvalidData)?;
                        packed <<= bits;
                    }
                }
            }
        }
        _ => {
            let mut pos = 0;
            while pos < tile.len() {
                let (color, extended) = if kind == 128 {
                    (pixel(data)?, true)
                } else {
                    let [index] = read(data)?;
                    (
                        *palette
                            .get(usize::from(index & 127))
                            .ok_or(ErrorKind::InvalidData)?,
                        index >= 128,
                    )
                };
                let mut end = pos + 1;
                if extended {
                    loop {
                        let [length] = read(data)?;
                        end += usize::from(length);
                        require(end <= tile.len())?;
                        if length != 255 {
                            break;
                        }
                    }
                }
                tile[pos..end].fill(color);
                pos = end;
            }
        }
    }
    Ok(())
}
