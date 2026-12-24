# Parley 0.11.1: CRLF and ICU4X compatibility

## Const bidi masks with ICU4X 2.3

ICU4X 2.3 deprecates `BidiClass::to_icu4c_value`, which Parley uses to build
compile-time bidi masks. Its supported [`From<BidiClass> for u16`](https://docs.rs/icu_properties/2.3.0/icu_properties/props/struct.BidiClass.html#impl-From%3CBidiClass%3E-for-u16)
returns the same numeric value but is not const, so it cannot replace this call
in a `const fn`. The patch adds `#[expect(deprecated)]` only to `mask`, with this
reason. The conversion, bit positions and bidi behavior remain unchanged;
warnings elsewhere remain enabled. Revisit this compatibility annotation when
ICU4X supplies a const replacement or Parley changes its mask representation.

## Preserve CRLF as one hard break

The plain-text file editor keeps raw UTF-8 separators so editing and undo cannot
normalize untouched files. Parley's mandatory-break analysis marked both the
boundary inside CRLF and the boundary after it mandatory. A two-line file thus
rendered as three lines, although its byte buffer and selection offsets survived.

This patch implements the CR × LF exception (Unicode line-breaking rule LB5)
when promoting the previous character's mandatory-break property, and suppresses
the CR cluster's explicit break in both line-breaking loops when the next logical
cluster is LF. The LF still ends the line. It retains
the original text and every byte offset. Lone CR, lone LF, and other mandatory
separators keep their existing behavior. No editor or stored format changes.

The opt-in `cargo run -p koru-ui --example notepad_probe` checks equivalent line
geometry for CRLF/LF/CR, byte-based selection, replacement and backspace with
real fonts, and reports bounded file editing/drawing timings. Pure FileText tests
cover BOM, mixed-separator round trips and limits; TextArea boundary tests cover
refused edits and preserved undo history without font-file reads.

The crate is fetched and checksum verified by `fetch-third-party.*`; only this
patch is committed. Its license is Apache-2.0 OR MIT, matching upstream. Remove
the patch when an upstream release fixes the mandatory-break analysis and the
probe passes without it.
