// SPDX-License-Identifier: MPL-2.0

// What the background makes of the page script's reading (TECHNICAL §6, §9;
// R12; D17; D29; D38; D40): the word floor, the picture list, the text limit
// and the capture summary. No browser API: Node tests it as it is.

import { LIMITS, utf8 } from './framing.mjs';

/** A page is an article if its reading yields at least this many words (R12). */
export const WORD_FLOOR = 30;

/** The address a picture has in the Markdown: never its original one. */
export function pictureAddress(index) {
  return `koru-clip:${index}`;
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
 * those are named in `commit`'s `left_out`.
 */
export function buildPictureList(images) {
  const list = [];
  const unlisted = [];
  const leftOut = [];
  for (const image of images) {
    if (list.length >= LIMITS.maxPictures) {
      leftOut.push(image.index);
      unlisted.push(image.index);
      continue;
    }
    const url = typeof image.url === 'string' ? image.url : '';
    if (!/^https?:/i.test(url) || utf8(url).length > LIMITS.maxAddressBytes) {
      unlisted.push(image.index);
      continue;
    }
    list.push({ index: image.index, url, loaded: image.loaded === true });
  }
  return { list, unlisted, leftOut };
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
  const { markdown } = cutMarkdown(capture.markdown, maxBytes);
  const kept = picturesIn(markdown);
  const pictureList = capture.pictureList.filter((entry) => kept.has(entry.index));
  const leftOut = capture.leftOut.filter((index) => kept.has(index));
  const pictureCount = kept.size === 0 ? 0 : Math.max(...kept) + 1;
  const listed = new Set(pictureList.map((entry) => entry.index));
  const missing = [...kept].filter((index) => index < pictureCount && !listed.has(index)).length;
  return {
    capture: {
      ...capture,
      markdown,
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

/** The picture indexes the Markdown still refers to. */
export function picturesIn(markdown) {
  const found = new Set();
  for (const match of markdown.matchAll(/\]\(koru-clip:(\d+)[\s)]/g)) found.add(Number(match[1]));
  return found;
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

  const { markdown, cut } = cutMarkdown(article.markdown ?? '');
  // Pictures that belonged to the cut part leave with it; the cut is at the
  // end, so those are the highest indexes and the rest keep theirs.
  const kept = cut ? picturesIn(markdown) : null;
  const images = kept ? article.images.filter((image) => kept.has(image.index)) : article.images;
  const pictureCount = kept ? (kept.size === 0 ? 0 : Math.max(...kept) + 1) : article.images.length;
  const { list, unlisted, leftOut } = buildPictureList(images);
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
      ? countWords(markdown.replace(/\]\(koru-clip:\d+(?: "[^"]*")?\)/g, ']'), article.lang || raw.lang || locale)
      : words,
    markdown,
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
