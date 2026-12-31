// SPDX-License-Identifier: MPL-2.0

// The limits and the framing of web-clip-v1 (contracts/web-clip-v1.md §1, §3;
// contracts/vectors/web-clip-v1/framing.json). The browser frames native
// messages itself; the extension uses these to keep every message it sends
// within the contract's 512 KiB, and its tests check the same bytes the helper
// reads.

export const PROTOCOL = 1;

export const LIMITS = Object.freeze({
  maxMessageBytes: 512 * 1024,
  maxChunkPayloadBytes: 256 * 1024,
  maxMarkdownBytes: 8 * 1024 * 1024,
  maxPictureBytes: 16 * 1024 * 1024,
  maxClipBytes: 256 * 1024 * 1024,
  maxPictures: 200,
  maxAddressBytes: 8 * 1024,
  // The picture list's own bound: 200 entries of the longest address, with
  // their fields (contract §3).
  maxPictureListBytes: 2 * 1024 * 1024,
  maxRecheck: 20,
});

const encoder = new TextEncoder();

/** The UTF-8 bytes of a string. */
export function utf8(text) {
  return encoder.encode(text);
}

/** How many bytes a message is as it travels: its JSON in UTF-8. */
export function messageBytes(message) {
  return utf8(JSON.stringify(message)).length;
}

/** Whether a message is within the contract's per-message limit. */
export function fitsInMessage(message) {
  return messageBytes(message) <= LIMITS.maxMessageBytes;
}

/**
 * One frame: a 32-bit unsigned length in the given byte order (the computer's
 * own; little-endian on every computer Koru runs on), then the UTF-8 JSON.
 */
export function encodeFrame(json, littleEndian = true) {
  const body = utf8(typeof json === 'string' ? json : JSON.stringify(json));
  if (body.length > LIMITS.maxMessageBytes) {
    throw new RangeError('message over the 512 KiB limit');
  }
  const frame = new Uint8Array(4 + body.length);
  new DataView(frame.buffer).setUint32(0, body.length, littleEndian);
  frame.set(body, 4);
  return frame;
}

/**
 * Reads a frame's length. A length over the limit is refused before anything
 * else is read: `{ ok: false, code: 'protocol' }`.
 */
export function readFrameLength(header, littleEndian = true) {
  if (header.length < 4) return { ok: false, code: 'protocol' };
  const view = new DataView(header.buffer, header.byteOffset, 4);
  const length = view.getUint32(0, littleEndian);
  if (length > LIMITS.maxMessageBytes) return { ok: false, code: 'protocol' };
  return { ok: true, length };
}
