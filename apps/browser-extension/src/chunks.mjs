// SPDX-License-Identifier: MPL-2.0

// Chunks (contracts/web-clip-v1.md §3): a part's bytes cut into chunks of at
// most 256 KiB decoded, each carried as standard base64 with padding. The
// extension only cuts; `Reassembly` is the receiving side's rules, kept here so
// the extension's tests hold the vectors to the same reading the helper gives
// them.

import { LIMITS } from './framing.mjs';

const BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;
const PIECE = 0x8000;

/** Bytes to standard base64, with padding. */
export function toBase64(bytes) {
  let binary = '';
  for (let i = 0; i < bytes.length; i += PIECE) {
    binary += String.fromCharCode.apply(null, bytes.subarray(i, i + PIECE));
  }
  return btoa(binary);
}

/** Standard base64 with padding to bytes, or null if it is not that. */
export function fromBase64(text) {
  if (typeof text !== 'string' || !BASE64.test(text)) return null;
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/**
 * One part's bytes as `chunk` messages: `seq` from 0 with no gap, `last` on the
 * final one, each payload at most `maxPayload` bytes. A part with no bytes is
 * one chunk with empty data and `last`. Cuts fall on byte boundaries, inside a
 * character if need be: the receiver joins the bytes before reading them.
 */
export function chunkPart(clipId, part, bytes, maxPayload = LIMITS.maxChunkPayloadBytes) {
  const chunks = [];
  let seq = 0;
  let offset = 0;
  do {
    const end = Math.min(offset + maxPayload, bytes.length);
    chunks.push({
      type: 'chunk',
      clip_id: clipId,
      part,
      seq,
      data: toBase64(bytes.subarray(offset, end)),
      last: end === bytes.length,
    });
    seq += 1;
    offset = end;
  } while (offset < bytes.length);
  return chunks;
}

function joined(pieces) {
  const total = pieces.reduce((sum, piece) => sum + piece.length, 0);
  const out = new Uint8Array(total);
  let at = 0;
  for (const piece of pieces) {
    out.set(piece, at);
    at += piece.length;
  }
  return out;
}

const refuse = (why) => ({ ok: false, code: 'protocol', why });

/**
 * The receiving side's reading of `begin` and `chunk`s on one port: order,
 * one clip, base64, and UTF-8 once a Markdown part is joined. Feed each
 * message to `accept`; the first refusal ends the sequence.
 */
export class Reassembly {
  constructor() {
    this.begin = null;
    this.parts = new Map();
    this.markdown = null;
    this.pictures = null;
  }

  accept(message) {
    if (message.type === 'begin') {
      if (this.begin) return refuse('a second begin');
      this.begin = message;
      return { ok: true };
    }
    if (message.type !== 'chunk') return refuse('not a chunk');
    if (!this.begin) return refuse('a chunk before begin');
    if (message.clip_id !== this.begin.clip_id) return refuse('a chunk for another clip');
    if (message.part !== 'markdown' && message.part !== 'picture_list') {
      return refuse('a part slice 1 does not read');
    }
    const state = this.parts.get(message.part) ?? { next: 0, done: false, pieces: [], bytes: 0 };
    this.parts.set(message.part, state);
    if (state.done) return refuse('a chunk after the part was finished');
    if (message.seq !== state.next) return refuse('a chunk out of order');
    const bytes = fromBase64(message.data);
    if (bytes === null) return refuse('data that is not base64');
    if (bytes.length > LIMITS.maxChunkPayloadBytes) return refuse('a chunk over 256 KiB');
    state.bytes += bytes.length;
    if (message.part === 'markdown' && state.bytes > LIMITS.maxMarkdownBytes) {
      return { ok: false, code: 'too_large', why: 'Markdown over 8 MiB' };
    }
    if (message.part === 'picture_list' && state.bytes > LIMITS.maxPictureListBytes) {
      return { ok: false, code: 'too_large', why: 'a picture list over 2 MiB' };
    }
    state.pieces.push(bytes);
    state.next += 1;
    if (message.last) {
      state.done = true;
      const all = joined(state.pieces);
      state.pieces = [];
      if (message.part === 'markdown') {
        try {
          this.markdown = new TextDecoder('utf-8', { fatal: true }).decode(all);
        } catch {
          return refuse('Markdown that is not UTF-8');
        }
      } else {
        try {
          const list = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(all));
          if (!Array.isArray(list)) return refuse('a picture list that is not an array');
          // Past 200 entries the list stops being read; the rest count missing.
          this.pictures = list.slice(0, LIMITS.maxPictures);
        } catch {
          return refuse('a picture list that is not JSON');
        }
      }
    }
    return { ok: true };
  }

  /** Indexes `begin` counts that the list does not name: counted missing (D40). */
  unlisted() {
    if (!this.begin || !this.pictures) return [];
    const listed = new Set(this.pictures.map((p) => p.index));
    const out = [];
    for (let i = 0; i < this.begin.picture_count; i += 1) if (!listed.has(i)) out.push(i);
    return out;
  }
}
