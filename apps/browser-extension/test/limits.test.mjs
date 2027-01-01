// SPDX-License-Identifier: MPL-2.0

// The limits, counted at each place (TECHNICAL §6; contract §3): the capture
// from the page script's reading, the background as it stores and sends, and
// the receiving side's rules (`Reassembly`, which the shared chunk vectors hold
// to the helper's). Each page is made from a recipe in
// contracts/vectors/web-clip-v1/limits.json; the helper's tests make the same
// bytes from the same recipes and must arrive at the same numbers
// (crates/koru-clip-core/src/tests/limits.rs). Nothing large is stored.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, test } from 'node:test';

import { cutMarkdown, limitStored, processCapture } from '../src/capture.mjs';
import { chunkPart, fromBase64, Reassembly } from '../src/chunks.mjs';
import { LIMITS, utf8 } from '../src/framing.mjs';

const vectors = JSON.parse(
  readFileSync(new URL('../../../contracts/vectors/web-clip-v1/limits.json', import.meta.url), 'utf8'),
);

/** FNV-1a, 64 bits, over bytes, in 16-bit limbs: 16 hex digits. */
export function fnv1a64(bytes) {
  let v0 = 0x2325;
  let v1 = 0x8422;
  let v2 = 0x9ce4;
  let v3 = 0xcbf2;
  for (let i = 0; i < bytes.length; i += 1) {
    v0 ^= bytes[i];
    // Times the prime 2^40 + 0x1b3.
    const t0 = v0 * 0x1b3;
    let t1 = v1 * 0x1b3;
    let t2 = v2 * 0x1b3;
    const t3 = v3 * 0x1b3;
    t2 += v0 << 8;
    const t3b = t3 + (v1 << 8);
    t1 += t0 >>> 16;
    v0 = t0 & 0xffff;
    t2 += t1 >>> 16;
    v1 = t1 & 0xffff;
    v3 = (t3b + (t2 >>> 16)) & 0xffff;
    v2 = t2 & 0xffff;
  }
  return [v3, v2, v1, v0].map((limb) => limb.toString(16).padStart(4, '0')).join('');
}

const pageOf = (segments) => segments.map((s) => s.text.repeat(s.times)).join('');

function address(index, { bytes, data_every: dataEvery }) {
  if (dataEvery && index % dataEvery === dataEvery - 1) {
    return `data:image/png;base64,${'A'.repeat(bytes - 22)}`;
  }
  return `https://pictures.example/${String(index).padStart(6, '0')}/${'a'.repeat(bytes - 32)}`;
}

/** A reading as the page script gives it, with this Markdown and these pictures. */
function reading(markdown, images = []) {
  return {
    url: 'https://example.org/limits',
    title: 'Limits',
    lang: 'en',
    dir: '',
    still_loading: false,
    article: {
      title: 'Limits',
      lang: 'en',
      dir: 'ltr',
      text: 'word '.repeat(40),
      markdown,
      images,
    },
  };
}

/** The bytes a part's chunks carry, decoded, as the receiver counts them. */
const sentBytes = (chunks) => chunks.reduce((sum, chunk) => sum + fromBase64(chunk.data).length, 0);

/** Feed a part to the receiving side's rules; its answer, and the bytes it holds. */
function receive(part, bytes, pictureCount = 0) {
  const r = new Reassembly();
  r.accept({ type: 'begin', clip_id: 'c', picture_count: pictureCount });
  for (const chunk of chunkPart('c', part, bytes)) {
    const answer = r.accept(chunk);
    if (!answer.ok) return { verdict: answer.code ?? 'protocol', r };
  }
  return { verdict: 'accepted', r };
}

describe('the text limit at each place (limits.json L1 to L6)', () => {
  for (const vector of vectors.markdown) {
    const { expect } = vector;
    test(`${vector.case}: ${vector.about}`, () => {
      const page = pageOf(vector.segments);
      const pageBytes = utf8(page);
      assert.equal(pageBytes.length, expect.bytes, 'the recipe makes the same page');
      assert.equal(fnv1a64(pageBytes), expect.fnv1a64);

      // 1. The capture, from the page script's reading.
      const capture = processCapture(reading(page), { locale: 'en' });
      const kept = utf8(capture.markdown);
      assert.equal(capture.textCut, expect.cut);
      assert.equal(kept.length, expect.kept_bytes);
      assert.equal(fnv1a64(kept), expect.kept_fnv1a64, 'what is kept is the page up to the cut');
      assert.ok(kept.length <= LIMITS.maxMarkdownBytes);
      new TextDecoder('utf-8', { fatal: true }).decode(kept);

      // 2. The background, as it stores and sends: the same count, nothing more to cut.
      const stored = limitStored(capture);
      assert.equal(stored.capture, capture);
      assert.equal(stored.markdownBytes, expect.kept_bytes);
      assert.equal(sentBytes(chunkPart('c', 'markdown', kept)), expect.kept_bytes);

      // 3. The receiving side: what was kept is accepted at the same count;
      //    the whole page, sent uncut, is answered as the helper answers it.
      const accepted = receive('markdown', kept);
      assert.equal(accepted.verdict, 'accepted');
      assert.equal(utf8(accepted.r.markdown).length, expect.kept_bytes);
      assert.equal(receive('markdown', pageBytes).verdict, expect.helper_whole);
    });
  }
});

describe('the cut lands on a block or a whole character, never inside one', () => {
  test('L3: no fence is left open', () => {
    const page = pageOf(vectors.markdown.find((v) => v.case === 'L3').segments);
    const { markdown } = cutMarkdown(page);
    assert.equal((markdown.match(/^```/gm) ?? []).length % 2, 0);
    assert.ok(markdown.endsWith('intro \n'));
  });

  test('L4: no table is cut through', () => {
    const page = pageOf(vectors.markdown.find((v) => v.case === 'L4').segments);
    const { markdown } = cutMarkdown(page);
    assert.ok(!markdown.includes('|'));
  });

  test('a fence of tildes, and a longer fence, close only on their own kind', () => {
    const md = 'one\n\n~~~~\na\n\n```\nb\n\n~~~\nc\n\n~~~~\n\nafter, long enough to be cut\n';
    assert.equal(cutMarkdown(md, md.length - 5).markdown, 'one\n\n~~~~\na\n\n```\nb\n\n~~~\nc\n\n~~~~\n');
    assert.equal(cutMarkdown(md, 30).markdown, 'one\n');
  });

  test('a fence inside a list item, indented, is still a fence', () => {
    const md = '- item\n\n    ```\n    a\n\n    b\n    ```\n\nlast block here\n';
    assert.equal(cutMarkdown(md, 30).markdown, '- item\n');
  });

  test('the background cuts again a capture that reached it over the limit', () => {
    const page = `![a](koru-clip:0)\n\n${'x'.repeat(40)}\n\n![b](koru-clip:1)\n`;
    const capture = processCapture(
      reading(page, [
        { index: 0, url: 'https://example.org/0.png', loaded: true },
        { index: 1, url: 'https://example.org/1.png', loaded: true },
      ]),
      { locale: 'en' },
    );
    assert.equal(capture.textCut, false);
    const { capture: again, markdownBytes } = limitStored(capture, 30);
    assert.equal(again.markdown, '![a](koru-clip:0)\n');
    assert.equal(markdownBytes, utf8(again.markdown).length);
    assert.equal(again.textCut, true);
    assert.equal(again.summary.text_cut, true);
    assert.deepEqual(
      again.pictureList.map((p) => p.index),
      [0],
    );
    assert.equal(again.pictureCount, 1);
  });
});

describe('the picture list at each place (limits.json P1, P2)', () => {
  for (const vector of vectors.picture_lists) {
    const { expect } = vector;
    test(`${vector.case}: ${vector.about}`, () => {
      const images = Array.from({ length: vector.count }, (_, index) => ({
        index,
        url: address(index, vector.address),
        loaded: false,
      }));
      const page = `# Pictures\n\n${images.map((i) => `![p](koru-clip:${i.index})`).join('\n\n')}\n`;

      // 1. The capture.
      const capture = processCapture(reading(page, images), { locale: 'en' });
      assert.equal(capture.pictureList.length, expect.listed);
      assert.equal(capture.pictureList.at(-1).index, expect.last_listed);
      assert.deepEqual(capture.leftOut, expect.left_out);
      assert.equal(capture.summary.pictures_missing, expect.unlisted);
      assert.equal(capture.pictureCount, vector.count);

      // 2. The background, as it sends: the list's bytes and chunks.
      const list = utf8(JSON.stringify(capture.pictureList));
      assert.equal(list.length, expect.list_bytes);
      assert.ok(list.length <= LIMITS.maxPictureListBytes);
      const chunks = chunkPart('c', 'picture_list', list);
      assert.equal(chunks.length, expect.list_chunks);
      assert.equal(sentBytes(chunks), expect.list_bytes);

      // 3. The receiving side reads every entry the capture listed.
      const received = receive('picture_list', list, vector.count);
      assert.equal(received.verdict, 'accepted');
      assert.equal(received.r.pictures.length, expect.helper_listed);
    });
  }

  test('a list over 2 MiB is too large as it arrives, and past 200 entries is not read', () => {
    const entries = Array.from({ length: 260 }, (_, index) => ({
      index,
      url: address(index, { bytes: 8192, data_every: 0 }),
      loaded: false,
    }));
    const over = utf8(JSON.stringify(entries));
    assert.ok(over.length > LIMITS.maxPictureListBytes);
    assert.equal(receive('picture_list', over, 260).verdict, 'too_large');
    const many = utf8(JSON.stringify(entries.map((e) => ({ ...e, url: 'https://e.example/p' }))));
    assert.equal(receive('picture_list', many, 260).r.pictures.length, 200);
  });
});

describe('pictures past the 200 written as links, at each place (limits.json P3, P4)', () => {
  for (const vector of vectors.picture_links) {
    const { expect } = vector;
    test(`${vector.case}: ${vector.about}`, () => {
      const images = Array.from({ length: vector.count }, (_, index) => ({
        index,
        url: address(index, vector.address),
        loaded: false,
        alt: vector.alt,
        title: '',
        in_link: false,
      }));
      const page = `# Pictures\n\n${images.map((i) => `![${vector.alt}](koru-clip:${i.index})`).join('\n\n')}\n`;

      // 1. The capture: the list, the links written, the cut, the counts.
      const capture = processCapture(reading(page, images), { locale: 'en' });
      assert.equal(capture.pictureList.length, expect.listed);
      assert.equal(capture.pictureList.at(-1).index, expect.last_listed);
      assert.equal(capture.leftOut.length, expect.left_out_count);
      assert.equal(capture.leftOut.at(-1), expect.left_out_last);
      assert.equal(capture.links.length, expect.linked);
      assert.equal(capture.summary.pictures_missing, expect.unlisted);
      assert.equal(capture.pictureCount, expect.picture_count);
      assert.equal(capture.summary.pictures_total, expect.picture_count);
      assert.equal(capture.textCut, expect.cut);
      const kept = utf8(capture.markdown);
      assert.equal(kept.length, expect.kept_bytes);
      assert.equal(fnv1a64(kept), expect.kept_fnv1a64);
      assert.ok(kept.length <= LIMITS.maxMarkdownBytes);
      // Cut at a block's end, after a whole link: no link is cut through.
      assert.ok(capture.markdown.endsWith('>)\n') || capture.markdown.endsWith(')\n'));
      // Every index left out and kept is written as a link or stays a
      // picture the reader makes nothing of; none is written twice.
      const linked = new Set(capture.links.map((link) => link.index));
      for (const index of capture.leftOut) {
        const url = images[index].url;
        if (url.startsWith('https:')) {
          assert.ok(linked.has(index), `${index} is linked`);
          assert.ok(!capture.markdown.includes(`koru-clip:${index})`));
        } else {
          assert.ok(!linked.has(index));
          assert.ok(capture.markdown.includes(`](koru-clip:${index})`));
        }
      }
      // No data address is ever written into the Markdown.
      assert.ok(!capture.markdown.includes('data:'));

      // 2. The background, as it stores: nothing more to cut, the same counts.
      const stored = limitStored(capture);
      assert.equal(stored.capture, capture);
      assert.equal(stored.markdownBytes, expect.kept_bytes);

      // 3. The receiving side: the kept page is accepted; the whole written
      //    page, sent uncut, is answered as the helper answers it.
      assert.equal(receive('markdown', kept).verdict, 'accepted');
      if (expect.cut) {
        const whole = page.replace(/!\[p\]\(koru-clip:(\d+)\)/g, (shape, index) =>
          Number(index) > expect.last_listed && images[index].url.startsWith('https:')
            ? `[p](<${images[index].url}>)`
            : shape,
        );
        const wholeBytes = utf8(whole);
        assert.equal(wholeBytes.length, expect.written_bytes);
        assert.equal(fnv1a64(wholeBytes), expect.written_fnv1a64);
        assert.equal(receive('markdown', wholeBytes).verdict, expect.helper_whole);
      }
    });
  }

  test('the background cuts again a capture with links, counting only what it keeps', () => {
    const images = Array.from({ length: 230 }, (_, index) => ({
      index,
      url: `https://pictures.example/${index}.png`,
      loaded: true,
      alt: `picture ${index}`,
      title: '',
      in_link: false,
    }));
    const page = `${images.map((i) => `![picture ${i.index}](koru-clip:${i.index})`).join('\n\n')}\n`;
    const capture = processCapture(reading(page, images), { locale: 'en' });
    assert.equal(capture.textCut, false);
    assert.equal(capture.links.length, 30);
    // Cut so that links 200 to 209 stay and 210 on go.
    const at = capture.links[10].start;
    const { capture: again } = limitStored(capture, utf8(capture.markdown.slice(0, at)).length);
    assert.equal(again.textCut, true);
    assert.deepEqual(
      again.links.map((link) => link.index),
      [200, 201, 202, 203, 204, 205, 206, 207, 208, 209],
    );
    assert.deepEqual(again.leftOut, [200, 201, 202, 203, 204, 205, 206, 207, 208, 209]);
    assert.equal(again.pictureCount, 210);
    assert.equal(again.summary.pictures_total, 210);
    assert.equal(again.summary.pictures_missing, 10);
    assert.equal(again.pictureList.length, 200);
    assert.ok(again.markdown.endsWith('(<https://pictures.example/209.png>)\n'));
  });

  test('one block alone over the limit is never cut through a link', () => {
    const images = Array.from({ length: 203 }, (_, index) => ({
      index,
      url: `https://pictures.example/${index}.png`,
      loaded: true,
      alt: 'p',
      title: '',
      in_link: false,
    }));
    // Every picture in one paragraph: one block, so the cut is inside it.
    const page = `${images.map((i) => `![p](koru-clip:${i.index})`).join(' ')}\n`;
    const full = processCapture(reading(page, images), { locale: 'en' });
    const link = full.links[1];
    // A limit that falls in the middle of the second link.
    const limit = utf8(full.markdown.slice(0, link.start + 12)).length;
    const { capture } = limitStored(full, limit);
    assert.equal(capture.markdown, full.markdown.slice(0, link.start));
    assert.deepEqual(capture.links.map((l) => l.index), [200]);
    assert.equal(capture.pictureCount, 201);
  });
});
