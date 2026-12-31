// SPDX-License-Identifier: MPL-2.0

// The extension against contracts/vectors/web-clip-v1: every message, every
// chunk sequence, and the framing limits.

import assert from 'node:assert/strict';
import { describe, test } from 'node:test';

import { chunkPart, fromBase64, Reassembly, toBase64 } from '../src/chunks.mjs';
import {
  encodeFrame,
  fitsInMessage,
  LIMITS,
  messageBytes,
  PROTOCOL,
  readFrameLength,
  utf8,
} from '../src/framing.mjs';
import {
  buildBegin,
  buildCancel,
  buildCommit,
  buildHello,
  validateFromExtension,
  validateFromHelper,
} from '../src/messages.mjs';
import { vectors } from './helpers.mjs';

const messages = vectors('messages');

describe('messages.json', () => {
  test('speaks the vectors protocol', () => {
    assert.equal(messages.protocol, PROTOCOL);
  });

  for (const c of messages.from_helper) {
    test(`${c.case}: the extension ${c.valid ? 'accepts' : 'refuses'} it (${c.why})`, () => {
      const result = validateFromHelper(c.json);
      assert.equal(result.ok, c.valid, result.why);
      if (!c.valid) assert.equal(result.code, c.expect_code);
    });
  }

  for (const c of messages.from_extension) {
    test(`${c.case}: read as the helper reads it, ${c.valid ? 'valid' : 'refused'} (${c.why})`, () => {
      const result = validateFromExtension(c.json);
      assert.equal(result.ok, c.valid, result.why);
      if (!c.valid) assert.equal(result.code, c.expect_code);
    });
  }

  const json = (name) => messages.from_extension.find((c) => c.case === name).json;
  const fromHello = (m) => ({
    extensionVersion: m.extension_version,
    browser: m.browser,
    purpose: m.purpose,
    clipId: m.clip_id,
    workspaceId: m.workspace_id,
    koruStore: m.koru_store,
    recheck: m.recheck.map((r) => ({
      clipId: r.clip_id,
      workspaceId: r.workspace_id,
      koruStore: r.koru_store,
    })),
  });

  for (const name of ['E1', 'E2', 'E3', 'E4']) {
    test(`${name}: the extension builds the same hello`, () => {
      assert.deepEqual(buildHello(fromHello(json(name))), json(name));
    });
  }

  for (const name of ['E5', 'E6']) {
    test(`${name}: the extension builds the same begin`, () => {
      const m = json(name);
      const built = buildBegin({
        clipId: m.clip_id,
        workspaceId: m.workspace_id,
        clickedAt: m.clicked_at,
        kind: m.kind,
        url: m.url,
        title: m.title,
        siteName: m.site_name,
        author: m.author,
        published: m.published,
        lang: m.lang,
        dir: m.dir,
        stillLoading: m.still_loading,
        textCut: m.text_cut,
        pictureCount: m.picture_count,
      });
      assert.deepEqual(built, m);
      assert.ok(validateFromExtension(built).ok);
    });
  }

  for (const name of ['E7', 'E8']) {
    test(`${name}: the extension cuts the same chunk`, () => {
      const m = json(name);
      const chunks = chunkPart(m.clip_id, m.part, fromBase64(m.data));
      assert.deepEqual(chunks, [m]);
    });
  }

  test('E9: the extension builds the same commit', () => {
    const m = json('E9');
    assert.deepEqual(
      buildCommit({ clipId: m.clip_id, sent: m.sent, leftOut: m.left_out, closedEarly: m.closed_early }),
      m,
    );
  });

  test('E10: the extension builds the same cancel', () => {
    const m = json('E10');
    assert.deepEqual(buildCancel({ clipId: m.clip_id }), m);
  });
});

describe('chunks.json', () => {
  const { sequences } = vectors('chunks');

  for (const c of sequences) {
    test(`${c.case}: ${c.valid ? 'reassembled' : `refused with ${c.expect_code}`} (${c.why})`, () => {
      const reassembly = new Reassembly();
      let refusal = null;
      for (const message of c.messages) {
        assert.ok(validateFromExtension(message).ok || !c.valid, `${message.type} is a valid message`);
        const result = reassembly.accept(message);
        if (!result.ok) {
          refusal = result;
          break;
        }
      }
      if (c.valid) {
        assert.equal(refusal, null, refusal?.why);
        if ('markdown' in c.expect) assert.equal(reassembly.markdown, c.expect.markdown);
        if ('pictures' in c.expect) {
          assert.deepEqual(reassembly.pictures, c.expect.pictures);
          assert.deepEqual(reassembly.unlisted(), c.expect.unlisted);
        }
      } else {
        assert.ok(refusal, 'the sequence is refused');
        assert.equal(refusal.code, c.expect_code);
      }
    });
  }

  test('K1 round trip: the extension cuts it inside a character and the bytes join back', () => {
    const k1 = sequences.find((c) => c.case === 'K1');
    const bytes = utf8(k1.expect.markdown);
    // Cut every 11 bytes: falls inside "Ü", "ö", "—" and the Japanese characters.
    const chunks = chunkPart(k1.messages[0].clip_id, 'markdown', bytes, 11);
    assert.ok(chunks.length > 3);
    const cutInside = chunks.some((c) => {
      const piece = fromBase64(c.data);
      try {
        new TextDecoder('utf-8', { fatal: true }).decode(piece);
        return false;
      } catch {
        return true;
      }
    });
    assert.ok(cutInside, 'at least one chunk ends inside a character');
    const reassembly = new Reassembly();
    for (const m of [k1.messages[0], ...chunks]) assert.ok(reassembly.accept(m).ok);
    assert.equal(reassembly.markdown, k1.expect.markdown);
  });

  test('an empty part is one chunk with empty data and last', () => {
    const chunks = chunkPart('0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d', 'markdown', new Uint8Array(0));
    assert.equal(chunks.length, 1);
    assert.equal(chunks[0].data, '');
    assert.equal(chunks[0].last, true);
    assert.equal(chunks[0].seq, 0);
  });

  test('a large part: every chunk at most 256 KiB decoded and every message under 512 KiB', () => {
    const size = 3 * LIMITS.maxChunkPayloadBytes + 12345;
    const bytes = new Uint8Array(size);
    for (let i = 0; i < size; i += 1) bytes[i] = (i * 131 + 7) & 0xff;
    const chunks = chunkPart('0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d', 'markdown', bytes);
    assert.equal(chunks.length, 4);
    chunks.forEach((c, i) => {
      assert.equal(c.seq, i);
      assert.equal(c.last, i === chunks.length - 1);
      assert.ok(fromBase64(c.data).length <= LIMITS.maxChunkPayloadBytes);
      assert.ok(messageBytes(c) <= LIMITS.maxMessageBytes, `chunk ${i} is ${messageBytes(c)} bytes`);
      assert.ok(fitsInMessage(c));
    });
    const joined = new Uint8Array(chunks.flatMap((c) => [...fromBase64(c.data)]));
    assert.deepEqual(joined, bytes);
  });

  test('base64 is standard, with padding, and nothing else', () => {
    assert.equal(toBase64(utf8('ab')), 'YWI=');
    assert.equal(fromBase64('YWI'), null);
    assert.equal(fromBase64('YW I='), null);
    assert.equal(fromBase64('YW-_'), null);
    assert.deepEqual(fromBase64(''), new Uint8Array(0));
  });
});

describe('framing.json', () => {
  const framing = vectors('framing');

  test('the limits are the contract limits', () => {
    assert.deepEqual(
      {
        max_message_bytes: LIMITS.maxMessageBytes,
        max_chunk_payload_bytes: LIMITS.maxChunkPayloadBytes,
        max_markdown_bytes: LIMITS.maxMarkdownBytes,
        max_picture_bytes: LIMITS.maxPictureBytes,
        max_clip_bytes: LIMITS.maxClipBytes,
        max_pictures: LIMITS.maxPictures,
        max_address_bytes: LIMITS.maxAddressBytes,
        max_picture_list_bytes: LIMITS.maxPictureListBytes,
        max_recheck: LIMITS.maxRecheck,
      },
      framing.limits,
    );
  });

  test('F1: one frame, byte for byte', () => {
    const f1 = framing.frames.find((f) => f.case === 'F1');
    assert.equal(Buffer.from(encodeFrame(f1.json)).toString('hex'), f1.frame_le_hex);
    const header = Buffer.from(f1.frame_le_hex, 'hex').subarray(0, 4);
    assert.deepEqual(readFrameLength(new Uint8Array(header)), { ok: true, length: f1.json.length });
  });

  test('F2: a length over the message limit is refused before anything is read', () => {
    const f2 = framing.frames.find((f) => f.case === 'F2');
    const header = new Uint8Array(4);
    new DataView(header.buffer).setUint32(0, f2.length, true);
    assert.deepEqual(readFrameLength(header), { ok: false, code: f2.expect_code });
    assert.throws(() => encodeFrame('x'.repeat(f2.length)), RangeError);
  });
});
