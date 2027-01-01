// SPDX-License-Identifier: MPL-2.0

// The page's reading made into a capture: the 30-word floor (R12), pictures
// written as koru-clip:<index>, the picture list and its 8 KiB rule (D40), and
// the text limit (D17).

import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { describe, test } from 'node:test';

import {
  buildPictureList,
  countWords,
  cutMarkdown,
  kindFor,
  pictureAddress,
  picturesIn,
  processCapture,
  WORD_FLOOR,
} from '../src/capture.mjs';
import { LIMITS, utf8 } from '../src/framing.mjs';
import { articleReading } from './helpers.mjs';

const pageScript = createRequire(import.meta.url)('../page/capture.js');

describe('the word floor (R12)', () => {
  test('is 30 words', () => {
    assert.equal(WORD_FLOOR, 30);
    assert.equal(kindFor(29), 'link');
    assert.equal(kindFor(30), 'article');
  });

  test('a 40-word article is an article', () => {
    const capture = processCapture(articleReading({ words: 40 }), { locale: 'en' });
    assert.equal(capture.kind, 'article');
    assert.equal(capture.summary.kind, 'article');
    assert.ok(capture.words >= 40);
  });

  test('a page with no readable body is a link: title and address, no Markdown', () => {
    const reading = {
      url: 'https://example.org/',
      title: 'Example',
      lang: '',
      dir: '',
      still_loading: true,
      article: null,
    };
    const capture = processCapture(reading, { locale: 'en' });
    assert.equal(capture.kind, 'link');
    assert.equal(capture.title, 'Example');
    assert.equal(capture.markdown, '');
    assert.deepEqual(capture.pictureList, []);
    assert.equal(capture.pictureCount, 0);
    assert.deepEqual(capture.facts, { lang: '', dir: 'auto' });
    assert.deepEqual(capture.summary, {
      kind: 'link',
      pictures_total: 0,
      pictures_missing: 0,
      text_cut: false,
    });
  });

  test('a reading under 30 words is a link too', () => {
    const capture = processCapture(articleReading({ words: 12, pictures: 2 }), { locale: 'en' });
    assert.equal(capture.kind, 'link');
    assert.equal(capture.markdown, '');
    assert.equal(capture.pictureCount, 0);
  });

  test('words are counted by the segmenter, so a language without spaces counts', () => {
    assert.equal(countWords('Two words.', 'en'), 2);
    assert.ok(countWords('日本語の文章を読みます', 'ja') > 1);
    assert.equal(countWords('', 'en'), 0);
  });
});

/** A fake element: what rewriteImages touches of an img. */
function fakeImg(attributes) {
  const attrs = new Map(Object.entries(attributes));
  return {
    attrs,
    getAttribute: (name) => (attrs.has(name) ? attrs.get(name) : null),
    setAttribute: (name, value) => attrs.set(name, String(value)),
    removeAttribute: (name) => attrs.delete(name),
  };
}

describe('pictures', () => {
  test('every picture is written as koru-clip:<index>, in document order', () => {
    const imgs = [
      fakeImg({ src: 'https://example.org/a.png', alt: 'a', srcset: 'https://example.org/a2.png 2x' }),
      fakeImg({ src: 'https://example.org/b.png', alt: 'b', title: 'Two\n\n  lines' }),
      fakeImg({ src: 'data:image/png;base64,AAAA' }),
    ];
    // The third sits inside a link with an address; an `a` with none is no link.
    imgs[2].parentNode = {
      nodeName: 'SPAN',
      parentNode: { nodeName: 'A', getAttribute: () => 'https://example.org/', parentNode: null },
    };
    imgs[1].parentNode = { nodeName: 'A', getAttribute: () => '', parentNode: null };
    const container = { querySelectorAll: (selector) => (selector === 'img' ? imgs : []) };
    const live = new Map([
      ['https://example.org/a.png', { url: 'https://example.org/a2.png', loaded: true }],
    ]);
    const found = pageScript.rewriteImages(container, live);
    assert.deepEqual(
      imgs.map((img) => img.getAttribute('src')),
      ['koru-clip:0', 'koru-clip:1', 'koru-clip:2'],
    );
    assert.equal(imgs[0].getAttribute('srcset'), null, 'no original address stays on the picture');
    assert.deepEqual(found, [
      { index: 0, url: 'https://example.org/a2.png', loaded: true, alt: 'a', title: '', in_link: false },
      { index: 1, url: 'https://example.org/b.png', loaded: false, alt: 'b', title: 'Two\nlines', in_link: false },
      { index: 2, url: 'data:image/png;base64,AAAA', loaded: false, alt: '', title: '', in_link: true },
    ]);
    assert.equal(pictureAddress(2), 'koru-clip:2');
  });

  test('the page script notes whether the browser had loaded each picture', () => {
    const doc = {
      images: [
        { src: 'https://example.org/a.png', currentSrc: 'https://example.org/a.png', complete: true, naturalWidth: 10 },
        { src: 'https://example.org/b.png', currentSrc: '', complete: false, naturalWidth: 0 },
      ],
    };
    const live = pageScript.liveImages(doc);
    assert.deepEqual(live.get('https://example.org/a.png'), { url: 'https://example.org/a.png', loaded: true });
    assert.deepEqual(live.get('https://example.org/b.png'), { url: 'https://example.org/b.png', loaded: false });
  });

  test('an address over 8 KiB is left out of the list and counted missing (D40)', () => {
    const long = `https://example.org/${'a'.repeat(LIMITS.maxAddressBytes)}`;
    const exact = `https://example.org/${'b'.repeat(LIMITS.maxAddressBytes - 20)}`;
    assert.equal(utf8(exact).length, LIMITS.maxAddressBytes);
    const { list, unlisted } = buildPictureList([
      { index: 0, url: 'https://example.org/0.png', loaded: true },
      { index: 1, url: long, loaded: true },
      { index: 2, url: exact, loaded: false },
    ]);
    assert.deepEqual(list.map((p) => p.index), [0, 2]);
    assert.deepEqual(unlisted, [1]);
  });

  test('the 8 KiB are counted in UTF-8 bytes, not characters', () => {
    const multibyte = `https://example.org/${'é'.repeat(4090)}`;
    assert.ok(multibyte.length < LIMITS.maxAddressBytes);
    assert.ok(utf8(multibyte).length > LIMITS.maxAddressBytes);
    assert.deepEqual(buildPictureList([{ index: 0, url: multibyte, loaded: true }]).unlisted, [0]);
  });

  test('a picture embedded as data, or held only by the browser, is not listed', () => {
    const { list, unlisted } = buildPictureList([
      { index: 0, url: 'data:image/png;base64,AAAA', loaded: true },
      { index: 1, url: 'blob:https://example.org/x', loaded: true },
      { index: 2, url: '', loaded: false },
      { index: 3, url: 'http://example.org/3.png', loaded: true },
    ]);
    assert.deepEqual(list, [{ index: 3, url: 'http://example.org/3.png', loaded: true }]);
    assert.deepEqual(unlisted, [0, 1, 2]);
  });

  test('past 200 pictures nothing more is listed, and those are left out', () => {
    const images = Array.from({ length: 205 }, (_, index) => ({
      index,
      url: `https://example.org/${index}.png`,
      loaded: true,
    }));
    const { list, unlisted, leftOut } = buildPictureList(images);
    assert.equal(list.length, 200);
    assert.deepEqual(leftOut, [200, 201, 202, 203, 204]);
    assert.deepEqual(unlisted, leftOut);
  });

  test('the capture carries the list, the count and the summary (D38)', () => {
    const reading = articleReading({ words: 120, pictures: 3 });
    reading.article.images[1].url = `https://example.org/${'x'.repeat(9000)}`;
    const capture = processCapture(reading, { locale: 'en' });
    assert.equal(capture.pictureCount, 3);
    assert.deepEqual(capture.pictureList.map((p) => p.index), [0, 2]);
    assert.deepEqual(capture.summary, {
      kind: 'article',
      pictures_total: 3,
      pictures_missing: 1,
      text_cut: false,
    });
    assert.equal(capture.facts.siteName, 'Example');
    assert.equal(capture.facts.dir, 'ltr');
  });
});

describe('the text limit (D17)', () => {
  test('Markdown within the limit is kept whole', () => {
    assert.deepEqual(cutMarkdown('# a\n\nb\n', 100), { markdown: '# a\n\nb\n', cut: false });
  });

  test('Markdown over the limit is cut at the last block that fits', () => {
    const md = '# Title\n\nFirst block.\n\nSecond block that is long.\n';
    const { markdown, cut } = cutMarkdown(md, 30);
    assert.equal(cut, true);
    assert.equal(markdown, '# Title\n\nFirst block.\n');
  });

  test('one block alone over the limit is cut at the last whole character', () => {
    const md = 'ééééé';
    const { markdown, cut } = cutMarkdown(md, 7);
    assert.equal(cut, true);
    assert.equal(markdown, 'ééé');
  });

  test('pictures in the cut part leave the list and the count', () => {
    const blocks = ['# T', 'x'.repeat(50), '![a](koru-clip:0)', 'y'.repeat(50), '![b](koru-clip:1)'];
    const reading = articleReading({ words: 60, pictures: 2 });
    reading.article.markdown = `${blocks.join('\n\n')}\n`;
    const md = reading.article.markdown;
    // Exercise the rule on a small limit through cutMarkdown and picturesIn.
    const { markdown } = cutMarkdown(md, 80);
    assert.deepEqual([...picturesIn(markdown)], [0]);
    // Turndown writes a picture's title after its address.
    assert.deepEqual([...picturesIn('![a](koru-clip:4 "A title")\n')], [4]);
  });

  test('text over 8 MiB is cut and the summary says so', () => {
    const reading = articleReading({ words: 60, pictures: 1 });
    const block = 'z'.repeat(1024 * 1024);
    reading.article.markdown = `![a](koru-clip:0)\n\n${Array(9).fill(block).join('\n\n')}\n`;
    const capture = processCapture(reading, { locale: 'en' });
    assert.equal(capture.textCut, true);
    assert.ok(utf8(capture.markdown).length <= LIMITS.maxMarkdownBytes);
    assert.equal(capture.summary.text_cut, true);
    assert.equal(capture.pictureCount, 1);
  });
});
