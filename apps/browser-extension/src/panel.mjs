// SPDX-License-Identifier: MPL-2.0

// The Koru panel's Recent saves, as slice 1 builds it, and the needs-you mark
// (TECHNICAL §7 "What Recent saves lists", §9 "The Koru panel"; EXPERIENCE
// "Coming back to a save"; design/Panel.dc.html, design/Button.dc.html; D18,
// D19, D27, Q12). Slice 1 lists only the rows that need the person or have
// news for them; the list of finished saves is slice 4's.
//
// Listed:
// - `unconfirmed`, with **Try again** and **Cancel**;
// - `cancelling`, with no actions until Koru can be reached;
// - a finished record not yet shown to the person (`unseen`): an unconfirmed
//   save that resolved, or a withdrawn one that came back, with **Open in
//   Koru** and **Undo**. It stays, turned into its result in place, until
//   the panel that showed it closes (Q12).
// A withdrawn record is never listed: after **Cancel** the row goes at once.
//
// The needs-you mark: a save Koru has not confirmed, or a result not yet
// shown that came back after a Cancel or is missing parts (design/
// Button.dc.html). It is computed from the records, never remembered.

import { act } from './act.mjs';
import { seen, UNSETTLED } from './record.mjs';
import { cancelFor, settle, tryEachUnsettled } from './unsettled.mjs';

/** The records Recent saves lists in slice 1, newest first. */
export async function listedRecords(store) {
  const records = await store.byState([...UNSETTLED, 'finished']);
  return records
    .filter((r) => UNSETTLED.includes(r.state) || r.unseen === true)
    .sort((a, b) => (b.clicked_at ?? 0) - (a.clicked_at ?? 0));
}

/** How many records want the needs-you mark. */
export function needsYouCount(records) {
  return records.filter(
    (r) =>
      r.state === 'unconfirmed' ||
      (r.state === 'finished' &&
        r.unseen === true &&
        (r.returned === true || r.outcome === 'saved_missing')),
  ).length;
}

/** The mark, from the records: `{ needsYou, title }`. */
export async function markFor(deps) {
  const needsYou = needsYouCount(await listedRecords(deps.store));
  return { needsYou, title: deps.words.buttonTitle(needsYou) };
}

/**
 * One opening of the panel, from the moment it connects until it closes.
 * `send(message)` reaches the panel page. Every record it lists is
 * remembered; when it closes, a finished one among them has been seen, and
 * leaves the list (Q12).
 */
export class PanelSession {
  constructor(deps, send) {
    this.deps = deps;
    this.send = send;
    /** Every clip this session has listed. */
    this.listed = new Set();
    /** Rows turned into the outcome of Open in Koru or Undo, kept until close. */
    this.after = new Map();
    this.closed = false;
  }

  /** Opened: the rows, then a try of each unsettled record (D18). */
  async open() {
    await this.refresh();
    return tryEachUnsettled(this.deps);
  }

  /** The rows as the records say now, and what was acted on. */
  async refresh() {
    if (this.closed) return [];
    const { store, words } = this.deps;
    const rows = [];
    for (const record of await listedRecords(store)) {
      const row = words.row(record);
      if (!row) continue;
      rows.push({ row, at: record.clicked_at ?? 0 });
    }
    for (const [clipId, { row, at }] of this.after) {
      const index = rows.findIndex((r) => r.row.clip_id === clipId);
      if (index >= 0) rows[index] = { row, at };
      else rows.push({ row, at });
    }
    rows.sort((a, b) => b.at - a.at);
    const out = rows.map((r) => r.row);
    for (const row of out) this.listed.add(row.clip_id);
    this.send({ type: 'rows', panel: words.panel(), rows: out });
    return out;
  }

  /** A button on a row: `{ clip_id, action }`. */
  async press({ clip_id: clipId, action }) {
    if (this.closed) return null;
    const deps = this.deps;
    if (action === 'retry') return settle(deps, clipId);
    if (action === 'cancel') return cancelFor(deps, { clipId });
    if (action !== 'open' && action !== 'undo') return null;
    const record = await deps.store.get(clipId);
    const row = record ? deps.words.row(record) : null;
    if (!row) return null;
    const outcome = await act(deps, { clipId, purpose: action });
    this.after.set(clipId, { row: deps.words.rowAfter(row, outcome), at: record.clicked_at ?? 0 });
    await this.refresh();
    return outcome;
  }

  /** Closed: the results it showed have been seen, and leave the list. */
  async close() {
    this.closed = true;
    const { store, log } = this.deps;
    for (const clipId of this.listed) {
      const record = await store.get(clipId);
      if (record?.state === 'finished' && record.unseen === true) {
        await store.put(seen(record));
        log('seen', { clip_id: clipId });
      }
    }
  }
}
