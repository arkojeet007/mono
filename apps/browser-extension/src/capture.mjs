// SPDX-License-Identifier: MPL-2.0

// What the background makes of the page script's reading (TECHNICAL §6, §9;
// R12; D17; D29; D38; D40): the word floor, the picture list, the text limit
// and the capture summary. No browser API: Node tests it as it is.

import { LIMITS, utf8 } from './framing.mjs';

/** A page is an article if its reading yields at least this many words (R12). */
export const WORD_FLOOR = 30;

/**
 * The address a listed picture has in the Markdown: never its original one.
 * A picture past the list's 200 is written as a link instead
 * ([`writePictureLinks`], contract §3).
 */
export function pictureAddress(index) {
  return `koru-clip:${index}`;
}

/**
 * An address the reader would link: `http` or `https`, something after the
 * scheme that does not start with `/`, and no space or control character
 * anywhere (koru-import-markdown `web.rs`, `is_web_address`). JavaScript's
 * `\s` is a little wider than Rust's whitespace, which only ever means no
 * link.
 */
export function isWebAddress(address) {
  if (typeof address !== 'string') return false;
  const scheme = /^https?:\/\//i.exec(address);
  if (!scheme) return false;
  const rest = address.slice(scheme[0].length);
  return rest !== '' && !rest.startsWith('/') && !/[\s\u0000-\u001f\u007f-\u009f]/u.test(address);
}

/**
 * `text` as Markdown that reads as exactly that text: every ASCII punctuation
 * mark escaped, and a control character (a line break too) a space. The
 * reader's own rule for a picture's words (`web.rs`, `escaped`).
 */
export function escapedText(text) {
  let out = '';
  for (const c of text) {
    if (/^[!-\/:-@[-`{-~]$/.test(c)) out += `\\${c}`;
    else if (/^[\u0000-\u001f\u007f-\u009f]$/u.test(c)) out += ' ';
    else out += c;
  }
  return out;
}

/**
 * A web address as a `<…>` link destination: the characters that would end
 * the destination or a table cell percent-encoded (`web.rs`, `encoded`).
 */
export function encodedAddress(address) {
  return address.replace(/[<>|\\]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, '0')}`);
}

/** Words, counted by the word segmenter, so a language without spaces counts. */
export function countWords(text, locale) {
  if (!text) return 0;
  const segmenter = new Intl.Segmenter(locale || undefined, { granularity: 'word' });
  let words = 0;
  for (const segment of segmenter.segment(text)) if (segment.isWordLike) words += 1;
  return words;
}

/** R12: an article at 30 words or more; anything less is saved as a link. */
export function kindFor(words) {
  return words >= WORD_FLOOR ? 'article' : 'link';
}

/**
 * The `picture_list` part from the pictures in article order (D40). A picture is
 * listed only with an `http` or `https` address of at most 8 KiB. Anything else
 * is left unlisted and counted missing: an address over 8 KiB is not carried;
 * a picture embedded as data, or held only by the browser (`blob:`), is for the
 * page to send as bytes, which slice 1 does not (D29), and is never an address
 * the helper could fetch or link. Past 200 pictures nothing more is listed, and
 * those are named in `commit`'s `left_out`; of those, `linkable` names the ones
 * with an address the reader would link, which are written into the Markdown
 * as links ([`writePictureLinks`]). They are still unlisted and counted
 * missing: slice 1 keeps no picture.
 */
export function buildPictureList(images) {
  const list = [];
  const unlisted = [];
  const leftOut = [];
  const linkable = [];
  for (const image of images) {
    if (list.length >= LIMITS.maxPictures) {
      leftOut.push(image.index);
      unlisted.push(image.index);
      if (isWebAddress(image.url) && utf8(image.url).length <= LIMITS.maxAddressBytes) {
        linkable.push(image.index);
      }
      continue;
    }
    const url = typeof image.url === 'string' ? image.url : '';
    if (!/^https?:/i.test(url) || utf8(url).length > LIMITS.maxAddressBytes) {
      unlisted.push(image.index);
      continue;
    }
    list.push({ index: image.index, url, loaded: image.loaded === true });
  }
  return { list, unlisted, leftOut, linkable };
}

/** Where `](koru-clip:<index>` is written, for each index written exactly once. */
function pictureTokens(markdown) {
  const at = new Map();
  const twice = new Set();
  for (const match of markdown.matchAll(/\]\(koru-clip:(\d+)(?=[ )])/g)) {
    const index = Number(match[1]);
    if (at.has(index)) twice.add(index);
    else at.set(index, match.index);
  }
  for (const index of twice) at.delete(index);
  return at;
}

/**
 * The Markdown with each picture in `linkable` written where it was as an
 * ordinary link to its address (contract §3): its alternative text as the
 * words, or the address when it has none, as the reader words the first 200.
 * A picture inside a link cannot open a link of its own, so it leaves its
 * alternative text as part of that link's words, as the reader does in a
 * table. Both are escaped so the page's text and address can only ever be
 * text and one destination.
 *
 * Each picture is found as Turndown wrote it: `![alt](koru-clip:<index>)`,
 * with ` "title"` before the `)` when it has one. Turndown escapes `[` and
 * `]` in the alternative text, so `![` cannot occur inside it and the last
 * one before the index is where the picture starts. A picture not found in
 * exactly that shape, or whose index is written more than once, is left as
 * it is: unlisted, the reader makes nothing of it, as before.
 *
 * Returns the Markdown and `links`: each rewritten picture's `index`, and
 * its `start`, `end` and `destination` (where `](<` is, or null for words
 * only) in the new Markdown, in order.
 */
export function writePictureLinks(markdown, images, linkable) {
  if (linkable.length === 0) return { markdown, links: [] };
  const byIndex = new Map(images.map((image) => [image.index, image]));
  const tokens = pictureTokens(markdown);
  const edits = [];
  for (const index of linkable) {
    const image = byIndex.get(index);
    const at = tokens.get(index);
    if (!image || at === undefined) continue;
    const start = markdown.lastIndexOf('![', at);
    if (start < 0) continue;
    const afterToken = at + `](koru-clip:${index}`.length;
    const title = typeof image.title === 'string' ? image.title : '';
    const tail = title ? ` "${title.replace(/"/g, '\\"')}")` : ')';
    if (!markdown.startsWith(tail, afterToken)) continue;
    edits.push({ index, image, start, end: afterToken + tail.length });
  }
  edits.sort((a, b) => a.start - b.start);
  let out = '';
  let from = 0;
  const links = [];
  for (const edit of edits) {
    if (edit.start < from) continue;
    out += markdown.slice(from, edit.start);
    const alt = typeof edit.image.alt === 'string' ? edit.image.alt : '';
    const start = out.length;
    let destination = null;
    if (edit.image.in_link === true) {
      out += escapedText(alt);
    } else {
      const words = alt.trim() === '' ? edit.image.url : alt;
      out += `[${escapedText(words)}]`;
      destination = out.length - 1;
      out += `(<${encodedAddress(edit.image.url)}>)`;
    }
    links.push({ index: edit.index, start, end: out.length, destination });
    from = edit.end;
  }
  out += markdown.slice(from);
  return { markdown: out, links };
}

/** The largest prefix of `text` that is at most `maxBytes` in UTF-8, cut at a whole character. */
function prefixWithin(text, maxBytes) {
  const bytes = utf8(text);
  if (bytes.length <= maxBytes) return text;
  let end = maxBytes;
  // Step back over continuation bytes (10xxxxxx) to a character boundary.
  while (end > 0 && (bytes[end] & 0xc0) === 0x80) end -= 1;
  return new TextDecoder().decode(bytes.subarray(0, end));
}

/** A line that opens or closes a fenced code block: its marker character and length. */
const FENCE = /^[ \t>]*(`{3,}|~{3,})(.*)$/;

/**
 * Where the last block of `text` that ends within it ends: the index of the
 * blank line after it, or -1 if no block ends. A blank line inside a fenced
 * code block does not end a block, so a cut never leaves a fence open. A
 * table has no blank line inside it, so it ends a block whole.
 */
function lastBlockEnd(text) {
  let fence = null;
  let last = -1;
  let start = 0;
  while (start < text.length) {
    let end = text.indexOf('\n', start);
    if (end === -1) end = text.length;
    const line = text.slice(start, end);
    const marker = FENCE.exec(line);
    if (fence === null) {
      if (marker) fence = { char: marker[1][0], length: marker[1].length };
      else if (line.trim() === '' && start > 0 && end < text.length) last = start - 1;
    } else if (
      marker &&
      marker[1][0] === fence.char &&
      marker[1].length >= fence.length &&
      marker[2].trim() === ''
    ) {
      fence = null;
    }
    start = end + 1;
  }
  return last;
}

/**
 * Markdown over its limit is cut at the last block that fits, or inside a block
 * at the last whole character if one block alone is over (D17, TECHNICAL §6).
 * Never inside a character; never inside a block while a whole block fits.
 * What is kept is always a prefix of `markdown`.
 */
export function cutMarkdown(markdown, maxBytes = LIMITS.maxMarkdownBytes) {
  if (utf8(markdown).length <= maxBytes) return { markdown, cut: false };
  const within = prefixWithin(markdown, maxBytes);
  const end = lastBlockEnd(within);
  const kept = end > 0 ? `${within.slice(0, end)}\n` : within;
  return { markdown: kept, cut: true };
}

/**
 * The background's count as it writes the capture (TECHNICAL §6, "Limits are
 * counted as bytes arrive"): the same rules again, on what is about to be
 * stored and sent. A capture already within them comes back unchanged, with
 * the bytes counted; one that is not is cut as the capture would have been.
 */
export function limitStored(capture, maxBytes = LIMITS.maxMarkdownBytes) {
  const bytes = utf8(capture.markdown).length;
  if (bytes <= maxBytes) return { capture, markdownBytes: bytes };
  const { markdown, links } = keepWithin(capture.markdown, capture.links ?? [], maxBytes);
  const kept = keptPictures(markdown, links);
  const pictureList = capture.pictureList.filter((entry) => kept.has(entry.index));
  const leftOut = capture.leftOut.filter((index) => kept.has(index));
  const pictureCount = kept.size === 0 ? 0 : Math.max(...kept) + 1;
  const listed = new Set(pictureList.map((entry) => entry.index));
  const missing = [...kept].filter((index) => index < pictureCount && !listed.has(index)).length;
  return {
    capture: {
      ...capture,
      markdown,
      links,
      pictureList,
      leftOut,
      pictureCount,
      textCut: true,
      summary: {
        ...capture.summary,
        pictures_total: pictureCount,
        pictures_missing: missing,
        text_cut: true,
      },
    },
    markdownBytes: utf8(markdown).length,
  };
}

/** The picture indexes the Markdown still refers to as `koru-clip:<index>`. */
export function picturesIn(markdown) {
  const found = new Set();
  for (const match of markdown.matchAll(/\]\(koru-clip:(\d+)[\s)]/g)) found.add(Number(match[1]));
  return found;
}

/** The pictures kept: those still written as `koru-clip:`, and the links kept. */
function keptPictures(markdown, links) {
  const kept = picturesIn(markdown);
  for (const link of links) kept.add(link.index);
  return kept;
}

/**
 * [`cutMarkdown`], and the links of [`writePictureLinks`] that are kept. The
 * cut keeps a prefix, so a link is kept when it ends within it. A link is
 * never cut through: when a block alone is over the limit and the cut falls
 * inside a link, it moves back to the link's start.
 */
function keepWithin(markdown, links, maxBytes = LIMITS.maxMarkdownBytes) {
  const { markdown: kept, cut } = cutMarkdown(markdown, maxBytes);
  if (!cut) return { markdown, cut, links };
  let end = kept.length;
  const through = links.find((link) => link.start < end && end < link.end);
  if (through) end = through.start;
  return {
    markdown: end === kept.length ? kept : markdown.slice(0, end),
    cut,
    links: links.filter((link) => link.end <= end),
  };
}

/** The Markdown with each link's destination taken out, for counting words. */
function withoutDestinations(markdown, links) {
  let out = markdown;
  for (const link of [...links].reverse()) {
    if (link.destination === null) continue;
    out = out.slice(0, link.destination + 1) + out.slice(link.end);
  }
  return out;
}

const fact = (value) => {
  if (typeof value !== 'string') return undefined;
  const trimmed = value.trim();
  return trimmed === '' ? undefined : trimmed;
};

const direction = (value) => (value === 'ltr' || value === 'rtl' ? value : 'auto');

/**
 * The capture from the page script's reading (page/capture.js), ready to be
 * written as `captured` and sent.
 *
 * `raw` is `{ url, title, lang, dir, still_loading, article }`, where `article`
 * is null when Readability found nothing, or `{ title, site_name, author,
 * published, lang, dir, text, markdown, images: [{ index, url, loaded }] }`.
 */
export function processCapture(raw, { locale } = {}) {
  const article = raw.article ?? null;
  const words = article ? countWords(article.text, article.lang || raw.lang || locale) : 0;
  const kind = article ? kindFor(words) : 'link';
  const title = fact(article?.title) ?? fact(raw.title) ?? raw.url;
  const stillLoading = raw.still_loading === true;

  if (kind === 'link') {
    return {
      kind,
      title,
      facts: { lang: fact(raw.lang) ?? '', dir: direction(raw.dir) },
      stillLoading,
      words: 0,
      markdown: '',
      pictureList: [],
      leftOut: [],
      pictureCount: 0,
      textCut: false,
      summary: { kind, pictures_total: 0, pictures_missing: 0, text_cut: false },
    };
  }

  const built = buildPictureList(article.images);
  // Pictures past the list's 200 with an address to link are written as
  // links first, so their addresses count toward the text limit.
  const written = writePictureLinks(article.markdown ?? '', article.images, built.linkable);
  const { markdown, cut, links } = keepWithin(written.markdown, written.links);
  // Pictures that belonged to the cut part leave with it; the cut is at the
  // end, so those are the highest indexes and the rest keep theirs.
  const kept = cut ? keptPictures(markdown, links) : null;
  const keeps = (index) => kept === null || kept.has(index);
  const pictureCount = kept ? (kept.size === 0 ? 0 : Math.max(...kept) + 1) : article.images.length;
  const list = built.list.filter((entry) => keeps(entry.index));
  const unlisted = built.unlisted.filter(keeps);
  const leftOut = built.leftOut.filter(keeps);
  return {
    kind,
    title,
    facts: {
      siteName: fact(article.site_name),
      author: fact(article.author),
      published: fact(article.published),
      lang: fact(article.lang) ?? fact(raw.lang) ?? '',
      dir: direction(article.dir ?? raw.dir),
    },
    stillLoading,
    // Cut text is counted from what is kept, its picture addresses left out.
    words: cut
      ? countWords(
          withoutDestinations(markdown, links).replace(/\]\(koru-clip:\d+(?: "[^"]*")?\)/g, ']'),
          article.lang || raw.lang || locale,
        )
      : words,
    markdown,
    // Where the links written for pictures are, for the background's own count
    // as it stores (`limitStored`). Not stored.
    links,
    pictureList: list,
    leftOut,
    pictureCount,
    textCut: cut,
    summary: {
      kind,
      pictures_total: pictureCount,
      pictures_missing: unlisted.length,
      text_cut: cut,
    },
  };
}
