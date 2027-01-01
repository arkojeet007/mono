// SPDX-License-Identifier: MPL-2.0

// A picture past the picture list's 200, written into the Markdown as an
// ordinary link to its address (contract §3): the cases of
// contracts/vectors/web-clip-v1/picture-links.json. The page controls the
// text and the address; here the extension must write exactly `written`, and
// the helper's tests (crates/koru-clip-core/src/tests/links.rs) build that
// into exactly the links and text the case names.

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, test } from 'node:test';

import {
  buildPictureList,
  encodedAddress,
  escapedText,
  isWebAddress,
  writePictureLinks,
} from '../src/capture.mjs';

const vectors = JSON.parse(
  readFileSync(new URL('../../../contracts/vectors/web-clip-v1/picture-links.json', import.meta.url), 'utf8'),
);

/** 200 listed pictures, then the case's picture as index 200. */
function imagesWith(picture) {
  const listed = Array.from({ length: 200 }, (_, index) => ({
    index,
    url: `https://pictures.example/${index}.png`,
    loaded: false,
    alt: '',
    title: '',
    in_link: false,
  }));
  return [...listed, { index: 200, loaded: false, ...picture }];
}

describe('a picture past the 200 is written as a link, or left as it was (picture-links.json)', () => {
  for (const vector of vectors.cases) {
    test(`${vector.case}: ${vector.about}`, () => {
      const images = imagesWith(vector.picture);
      const { linkable, leftOut, unlisted } = buildPictureList(images);
      assert.deepEqual(leftOut, [200]);
      assert.deepEqual(unlisted, [200], 'a written picture is still unlisted and counted missing');
      assert.equal(linkable.includes(200), vector.linkable);
      const { markdown, links } = writePictureLinks(vector.markdown, images, linkable);
      assert.equal(markdown, vector.written);
      assert.equal(links.length, vector.written === vector.markdown ? 0 : 1);
      // A rewritten picture leaves no `koru-clip:` address and no other
      // address than its own behind; an unwritten one is unchanged.
      if (links.length === 1) {
        assert.ok(!markdown.includes('koru-clip:200'));
        const [link] = links;
        assert.equal(link.index, 200);
        if (link.destination !== null) {
          assert.equal(markdown.slice(link.destination, link.destination + 3), '](<');
          assert.equal(markdown.slice(link.end - 2, link.end), '>)');
        }
      }
    });
  }
});

describe('the rules, as the reader has them', () => {
  test('a web address: http or https, a host, no space or control character', () => {
    for (const ok of ['https://e.example/a.png', 'HTTP://e.example', 'https://e.example/a(1).png']) {
      assert.equal(isWebAddress(ok), true, ok);
    }
    for (const no of [
      '',
      'https://',
      'https:///x',
      '//e.example/x',
      'ftp://e.example/x',
      'javascript:alert(1)',
      'data:image/png;base64,AA',
      'blob:https://e.example/x',
      'file:///etc/hosts',
      'https://e.example/a b',
      'https://e.example/a\tb',
      'https://e.example/a\u0085b',
      'https://e.example/a\u00a0b',
      'https://e.example/a\nb',
      undefined,
    ]) {
      assert.equal(isWebAddress(no), false, String(no));
    }
  });

  test('text escapes every ASCII punctuation mark and turns a control character into a space', () => {
    assert.equal(escapedText('a [b] *c* _d_ `e` <f> | \\ ! #'), 'a \\[b\\] \\*c\\* \\_d\\_ \\`e\\` \\<f\\> \\| \\\\ \\! \\#');
    assert.equal(escapedText('one\ntwo\tthree'), 'one two three');
    assert.equal(escapedText('日本語 é'), '日本語 é');
  });

  test('an address percent-encodes what would end the destination or a table cell', () => {
    assert.equal(encodedAddress('https://e.example/a<b>|c\\d(e)'), 'https://e.example/a%3Cb%3E%7Cc%5Cd(e)');
  });

  test('pictures past the 200 are found in order, each once, and only those asked for', () => {
    const images = Array.from({ length: 203 }, (_, index) => ({
      index,
      url: `https://pictures.example/${index}.png`,
      loaded: false,
      alt: `p${index}`,
      title: '',
      in_link: false,
    }));
    const page = images.map((i) => `![p${i.index}](koru-clip:${i.index})`).join('\n\n');
    const { linkable } = buildPictureList(images);
    assert.deepEqual(linkable, [200, 201, 202]);
    const { markdown, links } = writePictureLinks(page, images, linkable);
    assert.deepEqual(links.map((l) => l.index), [200, 201, 202]);
    assert.ok(markdown.includes('![p199](koru-clip:199)'), 'a listed picture stays as it was');
    assert.ok(markdown.endsWith('[p202](<https://pictures.example/202.png>)'));
    for (const link of links) {
      assert.ok(markdown.slice(link.start, link.end).startsWith(`[p${link.index}]`));
    }
  });
});
