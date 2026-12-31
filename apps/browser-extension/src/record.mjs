// SPDX-License-Identifier: MPL-2.0

// The record of one save and the states it moves through (TECHNICAL §7, "In
// the browser"). Each function returns a new record and refuses a move its
// state does not allow; the caller writes the result before it tells the
// person anything. Increment 1 uses the moves of the ordinary save and the
// first answer of each failure; the rest of the table comes with its increment.

export const STATES = Object.freeze([
  'reading',
  'captured',
  'sending',
  'unconfirmed',
  'cancelling',
  'waiting',
  'failed_kept',
  'withdrawn',
  'finished',
]);

/** What a finished record says happened. */
export const OUTCOMES = Object.freeze([
  'saved',
  'saved_missing',
  'saved_link',
  'not_saved_nothing_kept',
  // A later try found the clip had been in Koru and was deleted there since
  // (D13): Koru held it, so the page is let go.
  'clip_gone',
]);

/**
 * The states in which an attempt may be unsettled: Koru may have the clip.
 * Their page is kept until the person cancels or Koru is found to hold it.
 */
export const UNSETTLED = Object.freeze(['unconfirmed', 'cancelling']);

/** The page itself: what a finished or withdrawn record no longer holds. */
const PAGE_FIELDS = ['markdown', 'picture_list', 'left_out'];

export class IllegalMove extends Error {
  constructor(from, move) {
    super(`a ${from} record cannot ${move}`);
    this.name = 'IllegalMove';
  }
}

function from(record, allowed, move) {
  if (!allowed.includes(record.state)) throw new IllegalMove(record.state, move);
}

function withoutPage(record) {
  const out = { ...record };
  for (const field of PAGE_FIELDS) delete out[field];
  return out;
}

/** The record written at the click, before anything is shown. */
export function newRecord({ clipId, url, title, clickedAt }) {
  return {
    clip_id: clipId,
    state: 'reading',
    url,
    title,
    clicked_at: clickedAt,
    destination: null,
  };
}

/** The clip's destination, once Koru's answer fixes it (D14): a workspace in one Store. */
export function withDestination(record, { workspaceId, workspaceName, koruStore }) {
  from(record, ['reading', 'captured'], 'take a destination');
  return {
    ...record,
    destination: { workspace_id: workspaceId, workspace_name: workspaceName, koru_store: koruStore },
  };
}

/** From here, and not before, the page is kept. The summary is D38's. */
export function toCaptured(record, capture) {
  from(record, ['reading'], 'be captured');
  return {
    ...record,
    state: 'captured',
    kind: capture.kind,
    title: capture.title,
    facts: capture.facts,
    still_loading: capture.stillLoading,
    words: capture.words,
    picture_count: capture.pictureCount,
    text_cut: capture.textCut,
    markdown: capture.markdown,
    picture_list: capture.pictureList,
    left_out: capture.leftOut,
    summary: { ...capture.summary },
  };
}

export function toSending(record) {
  from(record, ['captured'], 'start sending');
  if (!record.destination) throw new IllegalMove(record.state, 'send without a destination');
  return { ...record, state: 'sending', commit_sent: false };
}

/** Written before `commit` is sent: from here the helper may publish. */
export function withCommitSent(record) {
  from(record, ['sending'], 'send commit');
  return { ...record, commit_sent: true };
}

/** The outcome a `saved` answer gives this record. */
export function savedOutcome(record, saved) {
  if (record.kind === 'link' || record.summary?.kind === 'link') return 'saved_link';
  return (saved.missing ?? []).length > 0 ? 'saved_missing' : 'saved';
}

/**
 * What a replayed save kept, from the record's own summary (D30). The helper
 * answers an earlier try's result with no counts. **Slice 1 keeps no
 * picture** (D29): every picture the article had is missing from the clip,
 * whether the page could give it or not, exactly as the helper counts it
 * (koru-clip-core `page.rs`), so the person reads the same numbers the first
 * try would have given.
 */
function replayedFacts(record) {
  const summary = record.summary ?? {};
  const total = Number.isInteger(summary.pictures_total) ? summary.pictures_total : undefined;
  const lost = total ?? 0;
  const missing = [];
  if (lost > 0) missing.push({ reason: 'pictures', count: lost });
  if (summary.text_cut === true) missing.push({ reason: 'text' });
  if (record.still_loading === true) missing.push({ reason: 'still_loading' });
  return {
    pictures_total: total,
    pictures_kept: total === undefined ? undefined : total - lost,
    missing,
  };
}

/**
 * The person pressed **Cancel** while the page was being sent (TECHNICAL §7,
 * "Cancel, by state"). Everything stays until Koru answers the `cancel`: it
 * may have the clip already (D16).
 */
export function toCancelling(record) {
  from(record, ['sending', 'unconfirmed'], 'be cancelled');
  return { ...record, state: 'cancelling' };
}

/**
 * Koru has the clip. The page is dropped; the summary and the result stay.
 * From `cancelling` too: a Cancel that came after Koru saved shows the saved
 * result, with Undo (D16).
 */
export function toSaved(record, saved) {
  from(record, ['reading', 'captured', 'sending', 'cancelling', 'unconfirmed'], 'be saved');
  const replayed = saved.replayed === true;
  const facts = replayed
    ? replayedFacts(record)
    : {
        pictures_total: saved.pictures_total,
        pictures_kept: saved.pictures_kept,
        missing: saved.missing ?? [],
      };
  const summary = record.summary ? { ...record.summary } : undefined;
  if (!replayed && summary && Number.isInteger(saved.pictures_total) && Number.isInteger(saved.pictures_kept)) {
    summary.pictures_total = saved.pictures_total;
    summary.pictures_missing = saved.pictures_total - saved.pictures_kept;
  }
  // `code` was an unsettled try's reason: a saved record has none.
  const { commit_sent: _settled, code: _code, ...rest } = withoutPage(record);
  return {
    ...rest,
    state: 'finished',
    outcome: savedOutcome(record, facts),
    summary,
    result: {
      workspace: { id: saved.workspace.id, name: saved.workspace.name },
      pictures_kept: facts.pictures_kept,
      pictures_total: facts.pictures_total,
      missing: facts.missing,
      replayed,
    },
  };
}

/** The page was handed to Koru and no answer settled it (D18). Everything stays. */
export function toUnconfirmed(record, { code } = {}) {
  from(record, ['sending'], 'be unconfirmed');
  if (!record.commit_sent) throw new IllegalMove(record.state, 'be unconfirmed before commit');
  return { ...record, state: 'unconfirmed', code: code ?? null };
}

/**
 * A later try ended without settling the clip, or was refused while an
 * earlier attempt is unsettled (TECHNICAL §7): the record stays
 * `unconfirmed`, never `failed_kept`, with the reason beside it.
 */
export function stillUnconfirmed(record, { code }) {
  from(record, ['unconfirmed'], 'stay unconfirmed');
  return { ...record, code: code ?? null };
}

/**
 * **Cancel** on a save Koru may have, and Koru found nothing (D19, D38): the
 * page is discarded, and the record keeps only what a late arrival needs to
 * be worded and rechecked. It is not listed. `recheck_counter` says when it
 * was last rechecked; 0 is never, so a new one is checked first.
 */
export function toWithdrawn(record) {
  from(record, UNSETTLED, 'be withdrawn');
  const out = {
    clip_id: record.clip_id,
    state: 'withdrawn',
    url: record.url,
    title: record.title,
    clicked_at: record.clicked_at,
    destination: record.destination,
    kind: record.kind,
    still_loading: record.still_loading,
    summary: record.summary ? { ...record.summary } : undefined,
    recheck_counter: 0,
  };
  if (out.summary === undefined) delete out.summary;
  if (out.kind === undefined) delete out.kind;
  if (out.still_loading === undefined) delete out.still_loading;
  return out;
}

/** A withdrawn record's last recheck, by the counter (TECHNICAL §7). */
export function rechecked(record, counter) {
  from(record, ['withdrawn'], 'be rechecked');
  return { ...record, recheck_counter: counter };
}

/**
 * A withdrawn save turned up in Koru after all (D19, D38): saved, worded from
 * the summary it kept, listed again with **Undo** and the needs-you mark until
 * the person has been shown it.
 */
export function toReturned(record, { workspace }) {
  from(record, ['withdrawn'], 'return');
  const facts = replayedFacts(record);
  const { recheck_counter: _counter, ...rest } = record;
  return {
    ...rest,
    state: 'finished',
    outcome: savedOutcome(record, facts),
    result: {
      workspace: { id: workspace.id, name: workspace.name },
      pictures_kept: facts.pictures_kept,
      pictures_total: facts.pictures_total,
      missing: facts.missing,
      replayed: true,
    },
    returned: true,
    unseen: true,
  };
}

/**
 * A later try found the clip was in Koru and has been deleted there since
 * (D13): Koru held it, so the page goes, and the record says where it is.
 */
export function toGone(record, { cause }) {
  from(record, UNSETTLED, 'be gone');
  const { commit_sent: _settled, code: _code, ...rest } = withoutPage(record);
  return { ...rest, state: 'finished', outcome: 'clip_gone', cause: cause ?? null };
}

/**
 * Listed in Recent saves until the person has been shown it (Q12): a result
 * that came after the confirmation had gone. Cleared when the panel that
 * showed it closes.
 */
export function withUnseen(record) {
  from(record, ['finished'], 'wait to be seen');
  return { ...record, unseen: true };
}

/** The panel that showed this result has closed: it leaves Recent saves (Q12). */
export function seen(record) {
  from(record, ['finished'], 'be seen');
  const { unseen: _unseen, ...rest } = record;
  return rest;
}

/**
 * Not saved, page kept. Only a settled attempt leads here: an answer before
 * `commit`, a port lost before it, or after it an `error` whose code is not
 * `unconfirmed` (TECHNICAL §6, "Which answers settle an attempt").
 */
export function toFailedKept(record, { code, cause }) {
  from(record, ['captured', 'sending'], 'fail and keep');
  const out = { ...record, state: 'failed_kept', code };
  if (cause !== undefined) out.cause = cause;
  delete out.commit_sent;
  return out;
}

/**
 * Kept until something the person or Koru does lets it go on: Koru is not set
 * up (`needs_setup`), or Koru could not say which workspace the person meant
 * (`destination`, D14). Then the record keeps no destination, only the
 * workspace Koru proposed, which the panel names when it asks.
 */
export function toWaiting(record, { reason, proposed }) {
  from(record, ['captured'], 'wait');
  const out = { ...record, state: 'waiting', reason };
  if (proposed !== undefined) out.proposed = proposed;
  return out;
}

/** Not saved, and nothing of the page is kept. */
export function toNothingKept(record, { reason }) {
  from(record, ['reading', 'captured', 'sending'], 'end with nothing kept');
  if (record.commit_sent) throw new IllegalMove(record.state, 'drop a page after commit');
  const out = { ...withoutPage(record), state: 'finished', outcome: 'not_saved_nothing_kept', reason };
  delete out.commit_sent;
  return out;
}

/** The person was shown this record's words. */
export function markShown(record, at) {
  return { ...record, shown_at: at };
}
