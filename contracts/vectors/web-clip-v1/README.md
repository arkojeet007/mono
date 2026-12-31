# Web clip v1 — vectors

The bytes of [`web-clip-v1.md`](../../web-clip-v1.md). The Rust side
(`crates/koru-clip-core`) reads them through `include_str!`, and the extension's
tests (`apps/browser-extension/test/`) read them from this folder, so both
sides are held to the same messages. A vector changes only with the contract.

**No case holds a real address, title, name or page.** The ids are synthetic
and the text is invented.

| File | What it pins |
| --- | --- |
| `messages.json` | E1–E16, messages from the extension; H1–H14, messages from the helper. Each is one message as it travels, before framing. A case with `valid: false` is refused with its `expect_code`. |
| `chunks.json` | K1–K10, message sequences on one port after `hello` was answered: reassembly across chunks (one cut inside a multibyte character), an empty part, the picture list in two chunks with one picture left unlisted, and each sequence that is refused. |
| `framing.json` | The limits as numbers, one frame in bytes (F1), and a length over the message limit (F2). |
| `limits.json` | L1–L6, pages at the Markdown limit, and P1–P2, picture lists at theirs: where the extension cuts and what it sends, and what the helper accepts. Each page is a **recipe**, made in each side's tests, because a page at 8 MiB is too large to keep. FNV-1a hashes show both sides made the same bytes. |

**Generated once, then edited by hand with the contract.** The generator
is not kept: the files are the contract, and a script that rewrote them would
be a second copy of it.
