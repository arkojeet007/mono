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
// - `failed_kept`: *Not saved, the page is kept*, with **Try again** and
//   **Cancel** (Increment 11);
// - `waiting` with no destination: the panel's question (panel use 2, D14).
// A withdrawn record is never listed: after **Cancel** the row goes at once.
//
// **The question** (Increment 11). When the panel opens, Koru is asked which
// workspace it has in front, and the pages waiting for a destination are
// listed under *Save them to Web clips in {workspace}?* Nothing is sent
// until the person answers, and then only to the workspace that question
// named: the answer carries the question's id, which is made from what was
// drawn (the workspace, its Store and the pages), and an answer to a
// question no longer on screen does nothing. If Koru cannot be asked, each
// waiting page is a *Not saved* row, whose **Try again** asks again.
//
// The needs-you mark: a save Koru has not confirmed, a page not saved or
// waiting for the person, or a result not yet shown that came back after a
// Cancel or is missing parts (design/Button.dc.html). It is computed from the
// records, never remembered.

import { act } from './act.mjs';
import { askKoru, needsAsking } from './kept.mjs';
import { seen, toSaved, UNSETTLED, withUnseen } from './record.mjs';
import { cancelSave } from './save.mjs';
import { cancelFor, deliverAndSettle, isBusy, tryAgain, tryEachUnsettled } from './unsettled.mjs';

/** The records Recent saves lists in slice 1, newest first. */
export async function listedRecords(store) {
  const records = await store.byState([...UNSETTLED, 'finished', 'failed_kept', 'waiting']);
  return records
    .filter(
      (r) =>
        UNSETTLED.includes(r.state) ||
        r.state === 'failed_kept' ||
        needsAsking(r) ||
        (r.state === 'finished' && r.unseen === true),
    )
    .sort((a, b) => (b.clicked_at ?? 0) - (a.clicked_at ?? 0));
}

/** How many records want the needs-you mark. */
export function needsYouCount(records) {
  return records.filter(
    (r) =>
      r.state === 'unconfirmed' ||
      r.state === 'failed_kept' ||
      needsAsking(r) ||
      (r.state === 'finished' &&
        r.unseen === true &&
        (r.returned === true || r.outcome === 'saved_missing')),
  ).length;
}

/** A question's id: what was drawn, so an answer is to exactly that. */
function questionId(target, clipIds) {
  return [target.koru_store, target.workspace_id, ...[...clipIds].sort()].join('|');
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
    /** The workspace Koru named when asked, `{ workspace_id, workspace_name, koru_store }`. */
    this.target = null;
    /** Whether Koru has been asked since the panel opened. */
    this.asked = false;
    /** The ask on its way, while Koru is being asked. */
    this.asking = null;
    /** The question as last drawn: `{ id, target, clipIds }`, or null. */
    this.question = null;
    /** Pages sent after the person answered, shown as *Saving…* until they end. */
    this.delivering = new Set();
  }

  /** Opened: the rows, then a try of each unsettled record (D18), and the question asked of Koru. */
  async open() {
    await this.refresh();
    return Promise.all([tryEachUnsettled(this.deps), this.asking]);
  }

  /**
   * Koru is asked which workspace it has in front, on a port of its own,
   * for the pages that wait for one (kept.mjs, `askKoru`). Nothing is sent.
   */
  async ask() {
    const { store, log } = this.deps;
    const waiting = (await store.byState(['waiting']))
      .filter((r) => needsAsking(r) && !isBusy(r.clip_id))
      .sort((a, b) => (b.clicked_at ?? 0) - (a.clicked_at ?? 0));
    if (waiting.length === 0 || this.closed) return null;
    const answer = await askKoru(this.deps, waiting[0].clip_id).catch(() => ({ kind: 'none', code: 'failed' }));
    if (this.closed) return answer;
    this.asked = true;
    if (answer.kind === 'named') {
      this.target = answer.target;
    } else {
      this.target = null;
      if (answer.kind === 'saved') {
        // Koru has that page already: it is saved, and the person is shown so.
        const record = await store.get(waiting[0].clip_id);
        if (record) await store.put(withUnseen(toSaved(record, answer.message)));
      }
      log('not_asked', { clip_id: waiting[0].clip_id, code: answer.code ?? answer.kind });
    }
    await this.refresh();
    return answer;
  }

  /** The rows as the records say now, and what was acted on. */
  async refresh() {
    if (this.closed) return [];
    const { store, words } = this.deps;
    const rows = [];
    const listed = await listedRecords(store);
    // A page waiting for a workspace while Koru has not been asked: when the
    // panel opens, and when a page comes to wait while it is open (a save in
    // doubt, or a kept page found by a restarted background). Asked once;
    // after that, Try again asks.
    if (
      !this.target &&
      !this.asked &&
      !this.asking &&
      listed.some((r) => needsAsking(r) && !isBusy(r.clip_id) && !this.delivering.has(r.clip_id))
    ) {
      this.asking = this.ask().finally(() => {
        this.asking = null;
      });
    }
    // Pages the person sent from the question say *Saving…* until they end;
    // they are never asked about again.
    const sending = (record) =>
      this.delivering.has(record.clip_id) && (record.state === 'waiting' || record.state === 'sending');
    // The pages the question asks about, when Koru has named a workspace.
    const asking = this.target
      ? listed.filter((r) => needsAsking(r) && !isBusy(r.clip_id) && !this.delivering.has(r.clip_id))
      : [];
    const asked = new Set(asking.map((r) => r.clip_id));
    for (const record of listed) {
      if (asked.has(record.clip_id) || sending(record)) continue;
      const row = words.row(record);
      if (!row) continue;
      rows.push({ row, at: record.clicked_at ?? 0 });
    }
    for (const clipId of this.delivering) {
      const record = await store.get(clipId);
      if (!record || !sending(record)) continue;
      const where = record.destination ?? this.target;
      const row = words.row({
        ...record,
        state: 'sending',
        destination: where ? { ...where } : null,
      });
      if (row) rows.push({ row, at: record.clicked_at ?? 0 });
    }
    for (const [clipId, { row, at }] of this.after) {
      const index = rows.findIndex((r) => r.row.clip_id === clipId);
      if (index >= 0) rows[index] = { row, at };
      else rows.push({ row, at });
    }
    rows.sort((a, b) => b.at - a.at);
    const out = rows.map((r) => r.row);
    for (const row of out) this.listed.add(row.clip_id);
    let question = null;
    if (asking.length > 0) {
      const clipIds = asking.map((r) => r.clip_id);
      this.question = { id: questionId(this.target, clipIds), target: this.target, clipIds };
      question = { id: this.question.id, ...words.question(asking, this.target.workspace_name) };
    } else {
      this.question = null;
    }
    this.send({ type: 'rows', panel: words.panel(), rows: out, question });
    return out;
  }

  /**
   * The person answered the question: `{ question, choice }`, `choice`
   * being `save` or `discard`. Only the question now on screen is answered:
   * its pages go to the workspace it named, which becomes their destination
   * (D14), or are let go. Anything else does nothing.
   */
  async answer({ question, choice }) {
    if (this.closed) return { outcome: 'closed' };
    const drawn = this.question;
    if (!drawn || typeof question !== 'string' || question !== drawn.id) return { outcome: 'stale' };
    if (choice !== 'save' && choice !== 'discard') return { outcome: 'stale' };
    this.question = null;
    const deps = this.deps;
    if (choice === 'discard') {
      for (const clipId of drawn.clipIds) await cancelSave(deps, { clipId });
      await this.refresh();
      return { outcome: 'discarded' };
    }
    for (const clipId of drawn.clipIds) this.delivering.add(clipId);
    await this.refresh();
    const results = [];
    for (const clipId of drawn.clipIds) {
      results.push(await deliverAndSettle(deps, clipId, { chosen: drawn.target }));
      this.delivering.delete(clipId);
      await this.refresh();
    }
    return { outcome: 'answered', results };
  }

  /** A button on a row: `{ clip_id, action }`. */
  async press({ clip_id: clipId, action }) {
    if (this.closed) return null;
    const deps = this.deps;
    if (action === 'retry') {
      const result = await tryAgain(deps, clipId);
      // A page with no destination: Koru named a workspace, and the question asks.
      if (result.outcome === 'ask') {
        this.target = result.target;
        this.asked = true;
        await this.refresh();
      }
      return result;
    }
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
