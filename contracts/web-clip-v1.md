# Web clip v1 — the browser extension and `koru-clip`

**Status: draft contract for the web clipper's slice 1**
([TECHNICAL.final.md](../docs/features/web-clipper/TECHNICAL.final.md) §6,
D14, D16, D18, D19, D22, D30, D35, D38 to D40, D43). Spoken between the Koru
browser extension (`apps/browser-extension/`) and the helper the browser
starts, `koru-clip` (`apps/koru-clip/`, built on `crates/koru-clip-core`). The
vectors in [`vectors/web-clip-v1/`](vectors/web-clip-v1/) are the contract's
bytes; both sides' tests read them.

**Amended once, on 2027-01-01, before anything shipped:** §3's `markdown`
row, so that a picture past the list's 200 with a web address is written as a
link rather than left with none. It stays version 1.

## 1. Framing

Native messaging, as every browser that hosts the extension defines it:

- **A message is a 32-bit unsigned length in the computer's native byte
  order, then that many bytes of UTF-8 JSON** holding one object.
- **Every message is at most 512 KiB**, the length counted in bytes. A
  browser accepts 1 MB from a helper and Chrome sends 64 MiB to one; 512 KiB
  is one rule for both directions and every browser. A longer message is a
  fault in its sender: the receiver answers `error` with `protocol` and
  closes.
- **Content larger than that travels in chunks** (§3). Bytes inside a chunk
  are standard base64, with padding.
- **Unknown fields are ignored. An unknown `type` is answered `error` with
  `protocol`.** Both sides state `protocol` in their first message, and the
  lower number is the one spoken. This document is protocol **1**.
- **The helper answers with codes and numbers, never sentences.** The
  extension words them.

## 2. Ports and attempts

A browser *port* starts one helper process and ends it.

- **A save opens its port at the click,** before the page is read, and the
  port closes when the result is in. Each try (**Try again**) opens its own.
  One port, with the helper it started, is an *attempt*.
- **Open in Koru and Undo each open a new port** (D39). Its `hello` carries
  `purpose` and is the whole request: it gets one answer, and nothing else
  follows on that port.

A save goes:

```
extension                          helper
  hello (purpose save) ─────────▶
                     ◀────────── ready | saved(replayed) | error
  begin ─────────────────────────▶
  chunk … (markdown, picture_list) ▶
  commit ────────────────────────▶   from here the helper may publish
                     ◀────────── progress …
                     ◀────────── saved | error
```

`cancel` may be sent at any point after `hello`, and is always answered (§4).

## 3. Chunks

A chunk carries part of one *part* of a clip:

| `part` | The bytes | In slice 1 |
| --- | --- | --- |
| `markdown` | The article as UTF-8 Markdown. A listed picture is written as an image whose address is `koru-clip:<index>`. A picture past the list's 200 entries whose address is `http` or `https`, with a host, no space or control character, and at most 8 KiB, is written where it was as an ordinary Markdown link to that address: `[words](<address>)`, the words its alternative text, or the address when it has none, with every ASCII punctuation mark escaped, and `<`, `>`, `\|` and `\\` in the address percent-encoded; inside a link, where a link cannot open, it leaves only its words. It is still unlisted, named in `commit`'s `left_out`, and counted missing. No other picture's original address is in the Markdown. | Sent |
| `picture_list` | UTF-8 JSON: an array of `{ "index": n, "url": "…", "loaded": bool }`, in index order across all chunks. An address over **8 KiB** is left out, and that picture is counted missing (D40). | Sent |
| `picture` | One picture's bytes; the chunk also carries `index`. | Not sent: slice 1 keeps no pictures (D29) |

- `seq` numbers a part's chunks from 0 with no gap; `last` is true on the
  final one. A part with no bytes is one chunk with empty `data` and `last`.
- **Each chunk's decoded payload is at most 256 KiB**, which keeps the
  encoded message under 512 KiB with room for its fields.
- A chunk out of order, repeated, for a part already finished, or for a
  `clip_id` other than the one begun is `error` `protocol`.
- **Limits are counted as bytes arrive** (TECHNICAL §6): Markdown over 8 MiB
  answers `too_large`, and the helper frees everything and closes. A picture
  list over 2 MiB (200 entries of the longest address, with their fields)
  answers `too_large` the same way. A list that names more than 200 pictures
  stops being read there; the rest are counted missing.
- **The picture list's entries are in index order**, each below `begin`'s
  `picture_count`. An entry out of order, repeated, past the count, or with
  an address over 8 KiB is `protocol`.
- **`commit` needs every part that was begun to be whole.** Markdown that is
  not UTF-8 once its chunks are joined is `protocol`.

## 4. From the extension

| `type` | Fields |
| --- | --- |
| `hello` | `protocol` (number), `extension_version`, `browser` (`chrome`, `edge`, `firefox`, `safari`), `purpose` (`save`, the default; `open`; `undo`), `clip_id` (UUID minted at the click), and if this clip already has a destination, `workspace_id` and `koru_store`. `recheck`: up to 20 `{ "clip_id", "workspace_id", "koru_store" }` (D19). |
| `begin` | `clip_id`; `workspace_id` (always: the clip's destination); `clicked_at` (the browser's time at the click, milliseconds since the Unix epoch); `kind` (`article` or `link`); `url`; `title`; `site_name`, `author`, `published` (each only if the page states it; `published` as the page gives it); `lang` and `dir` (`ltr`, `rtl` or `auto`) of the article; `still_loading`; `text_cut`; `picture_count`. |
| `chunk` | `clip_id`, `part`, `index` (for `picture` only), `seq`, `data` (base64), `last`. |
| `commit` | `clip_id`; `sent` (indexes of pictures the page sent); `left_out` (indexes left out because a limit was reached); `closed_early` (the tab went away before the page finished reading pictures). **From here the helper may publish.** |
| `cancel` | `clip_id`. Always answered: `cancelled`, or `saved` if Koru has the clip (D16). |

## 5. From the helper

| `type` | Fields |
| --- | --- |
| `ready` | `protocol`, `koru_version`, `state` (`ready` or `needs_setup`), `koru_store`, and for `ready` `workspace` (`{ "id", "name" }`) with `settled_for_ms`; `rechecked` (§7). |
| `progress` | `clip_id`, `done`, `total` (pictures). |
| `saved` | `clip_id`; `workspace` (`{ "id", "name" }`: where the clip is **now**); `pictures_kept` and `pictures_total` when known; `missing`: reasons anything is missing (§6); `replayed`: true when this is the result of an earlier try, and then no counts (D30). |
| `cancelled` | `clip_id`; `final` when the Store has answered with authority that the clip is not in it and will not be. Never sent in slice 1 (D22). |
| `opened`, `undone` | `clip_id`. The answers to a `hello` whose `purpose` is `open` or `undo` (D39). `opened` means Koru accepted the request. A clip already in Trash answers `undone` to `undo`. |
| `error` | `clip_id` if any; `code` (§6); with some codes, a detail field (§6). |

**What `hello` gets.** One answer of four kinds, each carrying `koru_store`
and, where it is `ready`, `rechecked`:

- the clip is already in Koru: `saved` with `replayed`, or `error`
  `clip_gone`;
- `hello` named a workspace: `ready` with it, or `error` `workspace_gone`;
- `hello` named none: `ready` with the workspace Koru names (`ClipTarget`);
- `purpose` `open` or `undo`: `opened`, `undone`, or `error` with
  `clip_gone`, `other_store`, `koru_unavailable` or `unconfirmed`.

**`koru_store`** is an opaque value the helper derives from its root's device
id. The extension only compares it. A clip's destination is a workspace in
one Store, and the record keeps both.

**`settled_for_ms`** is how long Koru's answer has been the workspace in
front, never longer than the truth. The extension fixes the destination only
if it is longer than the time since the click (D14).

## 6. Codes and reasons

| `code` | Means | Detail |
| --- | --- | --- |
| `needs_setup` | Koru has no Profile yet. | |
| `koru_unavailable` | The Agent or the gateway could not be reached or started within the bound. | |
| `refused` | The gateway answered and refused the helper. Never `koru_unavailable`. | |
| `workspace_gone` | The clip's workspace is no longer active. | `front`: `{ "id", "name" }` of the workspace now in front, if any |
| `clip_gone` | The clip is in Trash, or was removed for good. | `cause`: `trash` or `removed` |
| `write_failed` | The Store answered, and refused. | `cause`: `disk_full`, `read_only` or `store` |
| `unconfirmed` | Koru may have the clip and the helper cannot say: the publication was sent and not answered, or which workspace owns the page is unclear and nothing was sent. **To an action,** nothing was done. | |
| `too_large` | More text arrived than the limit allows. A fault in the sender. | |
| `other_store` | The clip's destination is in another Koru than the one that answered. | |
| `protocol` | A message the helper does not understand. | |

**Reasons** in `saved`'s `missing`, each `{ "reason": …, "count": n }` where
a count applies:

| `reason` | Means |
| --- | --- |
| `pictures` | `count` pictures were not kept, whatever the cause. |
| `text` | The text was cut at its limit (D17). |
| `still_loading` | The page was still loading when it was read. |
| `closed_early` | The tab went away before the page finished reading. |

## 7. `rechecked`

One answer for each id in `hello`'s `recheck`:
`{ "clip_id", "answer", … }`.

| `answer` | Means | Also carries |
| --- | --- | --- |
| `saved` | A workspace's list holds the clip, not in Trash. | `workspace` |
| `gone` | The clip was in Koru and has been deleted since. | |
| `never` | This Store answers with authority that it never will. Never sent in slice 1. | |
| `absent` | This is the Store it was sent to, and it does not find it. | |
| `elsewhere` | It was sent to another Store, which this one cannot speak for. | |

## 8. What settles an attempt

Koru may publish a clip only after `commit`. The answers that settle an
attempt, and the ones that do not, are TECHNICAL §6's table; this contract
does not restate them. In short: `saved` proves the clip is in Koru;
`cancelled`, or `error` with any code but `unconfirmed`, proves this attempt
published nothing; `unconfirmed`, or a port lost after `commit`, settles
nothing.
