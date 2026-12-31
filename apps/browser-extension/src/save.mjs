// SPDX-License-Identifier: MPL-2.0

// One save, from the click to what the person reads (TECHNICAL §8, "Saving an
// article"; §6; §7). Every browser API comes in through `deps`, so Node runs
// the whole flow with a fake port, a fake page and the in-memory store.
//
//   deps.store     the records' store (store.mjs)
//   deps.connect() a port to the helper: { postMessage(m), onMessage(fn),
//                  onDisconnect(fn(errorText)), disconnect() }
//   deps.page      { show(tabId, view), capture(tabId) }, each a Promise;
//                  `show` rejects when the page cannot be scripted
//   deps.clock     { now(), steady(), setTimeout(fn, ms), clearTimeout(id) }
//   deps.uuid()    a new clip id
//   deps.words     words.mjs
//   deps.identity  { extensionVersion, browser }
//   deps.locale    the browser's language, for counting words
//   deps.log(event, fields)  ids, codes, counts and times only

import { limitStored, processCapture } from './capture.mjs';
import { chunkPart } from './chunks.mjs';
import { applyRechecked, pickRechecks } from './recheck.mjs';
import { fitsInMessage, LIMITS, utf8 } from './framing.mjs';
import {
  buildBegin,
  buildCancel,
  buildCommit,
  buildHello,
  validateFromHelper,
} from './messages.mjs';
import {
  markShown,
  newRecord,
  toCancelling,
  toCaptured,
  toFailedKept,
  toNothingKept,
  toSaved,
  toSending,
  toUnconfirmed,
  toWaiting,
  withCommitSent,
  withDestination,
} from './record.mjs';

/** The whole save has 90 seconds from the click (R11). */
export const SAVE_DEADLINE_MS = 90_000;

/** The saves running in this background, by clip id: what **Cancel** reaches. */
const running = new Map();

/** Whether a save of `clipId` is running in this background, with its own port. */
export function isRunning(clipId) {
  return running.has(clipId);
}

/**
 * Another attempt that sends a kept page (kept.mjs) runs under the same
 * rule: one at a time per clip, and **Cancel** reaches it through
 * `cancelSave`. False if something already runs for the clip.
 */
export function claimRunning(clipId, control) {
  if (running.has(clipId)) return false;
  running.set(clipId, control);
  return true;
}

export function releaseRunning(clipId, control) {
  if (running.get(clipId) === control) running.delete(clipId);
}

/**
 * The page as it goes to the helper: `begin`, then the chunks of each part
 * (contract §2). `{ tooLarge: true }` when a record is over the limits (one
 * written by an older build, say): it is never sent for the helper to refuse.
 * Counted again here, as it leaves.
 */
export function pageMessages(record) {
  const clipId = record.clip_id;
  const begin = buildBegin({
    clipId,
    workspaceId: record.destination.workspace_id,
    clickedAt: record.clicked_at,
    kind: record.kind,
    url: record.url,
    title: record.title,
    siteName: record.facts?.siteName,
    author: record.facts?.author,
    published: record.facts?.published,
    lang: record.facts?.lang,
    dir: record.facts?.dir,
    stillLoading: record.still_loading,
    textCut: record.text_cut,
    pictureCount: record.picture_count,
  });
  if (!fitsInMessage(begin)) return { tooLarge: true };
  const markdownBytes = utf8(record.markdown);
  const listBytes = utf8(JSON.stringify(record.picture_list));
  if (
    markdownBytes.length > LIMITS.maxMarkdownBytes ||
    listBytes.length > LIMITS.maxPictureListBytes
  ) {
    return { tooLarge: true };
  }
  return {
    begin,
    parts: [
      ...chunkPart(clipId, 'markdown', markdownBytes),
      ...chunkPart(clipId, 'picture_list', listBytes),
    ],
  };
}

/**
 * Whether Koru's `ready` fixes the clip's destination (D14, TECHNICAL §6).
 *
 * Only if the workspace Koru names has been the answer for longer than the
 * time since the click. That time is the larger of two measures: the steady
 * one (`timing.steadyNow - timing.clickSteady`), which a moved clock cannot
 * shorten, and the wall-clock one (`timing.now - timing.clickedAt`). Without
 * the steady measure (the background restarted since the click) nothing is
 * fixed. Otherwise this returns null: nothing is sent, and the clip waits for
 * the panel to name the workspace and ask (Increment 11).
 */
export function destinationFromReady(ready, timing) {
  if (!Number.isFinite(timing.clickSteady) || !Number.isFinite(timing.steadyNow)) return null;
  const sinceClick = Math.max(timing.steadyNow - timing.clickSteady, timing.now - timing.clickedAt, 0);
  if (!(ready.settled_for_ms > sinceClick)) return null;
  return {
    workspaceId: ready.workspace.id,
    workspaceName: ready.workspace.name,
    koruStore: ready.koru_store,
  };
}

/** What a port's end means, from the browser's error text on disconnect. */
export function disconnectReason(errorText, heardFromHelper) {
  // Chrome: "Specified native messaging host not found." Koru is not on this
  // computer, or has not been opened since it gained the helper (D10).
  if (!heardFromHelper && /not found/i.test(errorText ?? '')) return 'not_on_computer';
  return 'port_lost';
}

/**
 * One attempt: a port and the helper it started. Messages are read in order
 * with `next()`, which resolves `{ kind: 'message', message }` or, once the
 * port has ended, `{ kind: 'lost', reason }`. A message the contract does not
 * allow ends the port (`protocol`).
 */
export function openAttempt(connect) {
  const queue = [];
  const waiters = [];
  let ended = null;
  let heard = false;
  const port = connect();

  const deliver = (item) => {
    const waiter = waiters.shift();
    if (waiter) waiter(item);
    else queue.push(item);
  };

  const attempt = {
    get ended() {
      return ended;
    },
    end(reason) {
      if (ended) return;
      ended = { kind: 'lost', reason };
      try {
        port.disconnect();
      } catch {
        // Already gone.
      }
      while (waiters.length > 0) waiters.shift()(ended);
    },
    close() {
      attempt.end('closed');
    },
    send(message) {
      if (ended) return false;
      if (!fitsInMessage(message)) throw new RangeError(`${message.type} over the message limit`);
      try {
        port.postMessage(message);
        return true;
      } catch {
        attempt.end('port_lost');
        return false;
      }
    },
    next() {
      if (queue.length > 0) return Promise.resolve(queue.shift());
      if (ended) return Promise.resolve(ended);
      return new Promise((resolve) => waiters.push(resolve));
    },
  };

  port.onMessage((message) => {
    if (ended) return;
    heard = true;
    if (!validateFromHelper(message).ok) {
      attempt.end('protocol');
      return;
    }
    deliver({ kind: 'message', message });
  });
  port.onDisconnect((errorText) => attempt.end(disconnectReason(errorText, heard)));
  return attempt;
}

/**
 * Saves the page in `tab` ({ id, url, title }). Resolves to the record as it
 * was last written; `{ clip_id, state: 'not_scriptable' }` when the page
 * could not show the confirmation (the Koru panel says so, from a later
 * increment; nothing is recorded); or `{ clip_id, state: 'cancelled' }` when
 * the person pressed **Cancel** and nothing of the page is in Koru.
 *
 * **Cancel** (D25; TECHNICAL §7 "Cancel, by state", §8 "Cancel") is pressed
 * on the confirmation while it says *Saving…*, and reaches this save through
 * `cancelSave`:
 * - **Before anything is sent** (`reading`, `captured`): the record and the
 *   page go, the port is closed, and the confirmation closes.
 * - **While sending** (`sending`): the record becomes `cancelling` and keeps
 *   everything, and `cancel` goes on the same port. `cancelled`, or a settled
 *   `error`: nothing is in Koru, and the record goes. `saved`: Koru had it,
 *   and the person sees it saved, with **Undo** (D16). Never "cancelled"
 *   about a clip in Koru.
 * - **No answer** to the `cancel` after `commit`: Koru may have the clip, and
 *   the record stays `cancelling`. The confirmation says *Cancelling…*, with
 *   no buttons, and fades; the panel's row carries it from there, and
 *   unsettled.mjs asks again on a new port (D19).
 */
export async function saveTab(deps, tab) {
  const { store, page, clock, words, identity, log } = deps;
  const clipId = deps.uuid();
  const clickSteady = clock.steady();
  let record = newRecord({ clipId, url: tab.url, title: tab.title ?? '', clickedAt: clock.now() });
  // Written before anything is shown (TECHNICAL §7).
  await store.put(record);
  // Every contact carries the withdrawn saves checked longest ago (D19).
  const recheck = await pickRechecks(store).catch(() => []);

  // Whether the page is kept on disk: a `captured` write that fails still
  // lets the page be sent from memory, and then it is never said to be kept.
  let kept = false;
  const write = async (next) => {
    record = next;
    try {
      await store.put(next);
    } catch {
      kept = false;
      log('record_write_failed', { clip_id: clipId, state: next.state });
    }
    return record;
  };

  const tell = async () => {
    const view = words.forRecord(record);
    if (!view) return;
    try {
      await page.show(tab.id, view);
      await write(markShown(record, clock.now()));
    } catch {
      // The page is gone or will not be scripted: the result waits for the
      // panel (a later increment), and the record says it was not shown.
    }
  };

  // Two things start at once: the confirmation, and the port with `hello`.
  const attempt = openAttempt(deps.connect);

  // Cancel: asked once, from the confirmation (D25).
  let cancelAsked = false;
  let pressCancel;
  const cancelPressed = new Promise((resolve) => {
    pressCancel = resolve;
  });
  running.set(clipId, {
    cancel() {
      if (cancelAsked) return false;
      cancelAsked = true;
      pressCancel({ kind: 'cancel' });
      return true;
    },
  });
  // Nothing of the page is in Koru, and that is known: the record and the
  // page go, and then the confirmation (TECHNICAL §8, "Cancel").
  const dropCancelled = async () => {
    attempt.close();
    const state = record.state;
    try {
      await store.delete(clipId);
    } catch {
      log('record_write_failed', { clip_id: clipId, state: 'cancelled' });
    }
    log('cancelled', { clip_id: clipId, state });
    await page.hide(tab.id).catch(() => {});
    return { clip_id: clipId, state: 'cancelled' };
  };
  // While sending: everything is kept until Koru answers the `cancel`.
  const startCancelling = async () => {
    await write(toCancelling(record));
    attempt.send(buildCancel({ clipId }));
    log('cancelling', { clip_id: clipId, commit_sent: record.commit_sent === true });
  };
  let expire;
  const expired = new Promise((resolve) => {
    expire = resolve;
  });
  const deadline = clock.setTimeout(() => {
    attempt.end('timeout');
    expire();
  }, SAVE_DEADLINE_MS);
  // Nothing the page does may hold the save past its deadline.
  const bounded = (promise, onExpiry) => Promise.race([promise, expired.then(() => onExpiry)]);
  try {
    attempt.send(
      buildHello({
        extensionVersion: identity.extensionVersion,
        browser: identity.browser,
        purpose: 'save',
        clipId,
        recheck,
      }),
    );
    const showing = await bounded(
      page.show(tab.id, words.saving(clipId)).then(
        () => true,
        () => false,
      ),
      false,
    );
    if (!showing) {
      attempt.close();
      await store.delete(clipId);
      log('not_scriptable', { clip_id: clipId });
      return { clip_id: clipId, state: 'not_scriptable' };
    }
    const capturing = bounded(
      page.capture(tab.id).then(
        (raw) => ({ raw }),
        () => ({ failed: true }),
      ),
      { failed: true },
    );

    // The page is kept as soon as it is read, whether or not Koru has
    // answered yet (TECHNICAL §7, `captured`): a background restarted while
    // Koru starts finds the page kept, with or without a destination.
    const keep = async (raw) => {
      const { capture } = limitStored(processCapture(raw, { locale: deps.locale }));
      record = toCaptured(record, capture);
      try {
        await store.put(record);
        kept = true;
      } catch {
        log('record_write_failed', { clip_id: clipId, state: 'captured' });
      }
    };
    const answering = attempt.next();
    let reading = null;
    const first = await Promise.race([
      answering.then((got) => ({ kind: 'answer', got })),
      capturing.then((got) => ({ kind: 'reading', got })),
      cancelPressed,
    ]);
    if (first.kind === 'cancel') return await dropCancelled();
    if (first.kind === 'reading') {
      reading = first.got;
      if (!reading.failed) await keep(reading.raw);
      if (cancelAsked) return await dropCancelled();
    }

    // Koru's answer to `hello`, unless Cancel comes first.
    const answer =
      first.kind === 'answer' ? first.got : await Promise.race([answering, cancelPressed]);
    if (answer.kind === 'cancel') return await dropCancelled();
    let hello;
    if (answer.kind === 'lost') {
      hello = { kind: 'lost', code: answer.reason };
    } else {
      const m = answer.message;
      if (m.type === 'ready' && m.state === 'ready') {
        const destination = destinationFromReady(m, {
          clickedAt: record.clicked_at,
          clickSteady,
          now: clock.now(),
          steadyNow: clock.steady(),
        });
        if (destination) {
          await write(withDestination(record, destination));
          hello = { kind: 'ready' };
        } else {
          hello = {
            kind: 'in_doubt',
            proposed: {
              workspace_id: m.workspace.id,
              workspace_name: m.workspace.name,
              koru_store: m.koru_store,
            },
          };
        }
      } else if (m.type === 'ready') {
        hello = { kind: 'needs_setup' };
      } else if (m.type === 'error') {
        hello = { kind: 'error', code: m.code, cause: m.cause };
      } else if (m.type === 'saved' && m.clip_id === clipId) {
        hello = { kind: 'saved', message: m };
      } else {
        hello = { kind: 'lost', code: 'protocol' };
      }
    }
    if (hello.kind !== 'ready') attempt.close();
    if (answer.kind === 'message' && answer.message.type === 'ready') {
      await applyRechecked(deps, recheck, answer.message.rechecked).catch(() => {
        log('record_write_failed', { clip_id: clipId, state: 'rechecked' });
      });
    }

    if (hello.kind === 'saved') {
      await write(toSaved(record, hello.message));
      await tell();
      return record;
    }

    // The page's reading, unless Cancel comes first.
    if (reading === null) {
      reading = await Promise.race([capturing, cancelPressed]);
      if (reading.kind === 'cancel') return await dropCancelled();
    }
    if (reading.failed) {
      attempt.close();
      await write(toNothingKept(record, { reason: 'not_read' }));
      log('not_read', { clip_id: clipId });
      await tell();
      return record;
    }
    // Counted again as it is written (TECHNICAL §6): the same rules as the
    // capture, so what is stored, and later sent, is never over them.
    if (record.state === 'reading') await keep(reading.raw);
    if (cancelAsked) return await dropCancelled();

    if (hello.kind !== 'ready') {
      if (hello.kind === 'needs_setup' && kept) {
        await write(toWaiting(record, { reason: 'needs_setup' }));
      } else if (hello.kind === 'in_doubt' && kept) {
        await write(toWaiting(record, { reason: 'destination', proposed: hello.proposed }));
        log('not_sent', { clip_id: clipId, code: 'destination' });
        // Nothing to say on the page: the panel asks (Increment 11).
        await page.hide(tab.id).catch(() => {});
        return record;
      } else if (hello.code === 'not_on_computer' || !kept) {
        await write(toNothingKept(record, { reason: hello.code ?? hello.kind }));
      } else {
        await write(toFailedKept(record, { code: hello.code, cause: hello.cause }));
      }
      log('not_sent', { clip_id: clipId, code: hello.code ?? hello.kind });
      await tell();
      return record;
    }

    // Send: `begin`, the parts, then `commit` (contract §2).
    await write(toSending(record));
    const failBeforeCommit = async (code) => {
      attempt.close();
      await write(
        kept ? toFailedKept(record, { code }) : toNothingKept(record, { reason: code }),
      );
      log('not_sent', { clip_id: clipId, code });
      await tell();
      return record;
    };
    const { begin, parts, tooLarge } = pageMessages(record);
    if (tooLarge) return await failBeforeCommit('too_large');
    let sent = attempt.send(begin);
    for (const chunk of parts) sent = sent && attempt.send(chunk);
    if (!sent) return await failBeforeCommit(attempt.ended?.reason ?? 'port_lost');

    if (cancelAsked) {
      // Pressed while the page went out: `commit` is never sent, so nothing
      // can be published; the helper is told, and answers.
      await startCancelling();
    } else {
      // `commit_sent` is on disk before `commit` leaves: from here Koru may publish.
      await write(withCommitSent(record));
      attempt.send(
        buildCommit({ clipId, sent: [], leftOut: record.left_out, closedEarly: false }),
      );
    }

    // The answer. A press of Cancel may still come while it is awaited; the
    // read in flight is kept, so no message is lost to a race.
    let inFlight = null;
    const nextOrCancel = async () => {
      inFlight ??= attempt.next();
      const got =
        record.state === 'cancelling' ? await inFlight : await Promise.race([inFlight, cancelPressed]);
      if (got.kind !== 'cancel') inFlight = null;
      return got;
    };
    for (;;) {
      const next = await nextOrCancel();
      if (next.kind === 'cancel') {
        await startCancelling();
        continue;
      }
      const cancelling = record.state === 'cancelling';
      if (next.kind === 'lost') {
        if (cancelling && !record.commit_sent) return await dropCancelled();
        if (cancelling) {
          // Koru may have the clip: the record stays `cancelling`, and is
          // cancelled on a new port (D19, unsettled.mjs).
          log('cancel_unanswered', { clip_id: clipId, code: next.reason });
          break;
        }
        // Lost, or 90 seconds, after `commit`: unsettled (D18).
        await write(toUnconfirmed(record, { code: next.reason }));
        log('unconfirmed', { clip_id: clipId, code: next.reason });
        break;
      }
      const m = next.message;
      if (m.type === 'progress' && m.clip_id === clipId) continue;
      if (m.type === 'saved' && m.clip_id === clipId) {
        // From `cancelling` too: Koru had it, and says so (D16).
        attempt.close();
        await write(toSaved(record, m));
        break;
      }
      if (cancelling && m.type === 'cancelled' && m.clip_id === clipId) {
        return await dropCancelled();
      }
      attempt.close();
      if (cancelling && m.type === 'error' && m.code !== 'unconfirmed') {
        // Settled, and the person cancelled: nothing is in Koru.
        return await dropCancelled();
      }
      if (cancelling) {
        log('cancel_unanswered', { clip_id: clipId, code: m.type === 'error' ? m.code : 'protocol' });
        break;
      }
      if (m.type === 'error' && m.code !== 'unconfirmed') {
        // Settled: this attempt published nothing and never will.
        await write(
          kept
            ? toFailedKept(record, { code: m.code, cause: m.cause })
            : toNothingKept({ ...record, commit_sent: false }, { reason: m.code }),
        );
        log('not_saved', { clip_id: clipId, code: m.code });
      } else {
        const code = m.type === 'error' ? m.code : 'protocol';
        await write(toUnconfirmed(record, { code }));
        log('unconfirmed', { clip_id: clipId, code });
      }
      break;
    }
    await tell();
    return record;
  } finally {
    clock.clearTimeout(deadline);
    attempt.close();
    running.delete(clipId);
  }
}

/** The states whose record says nothing of the page is in Koru, and that it is known. */
const NOTHING_WITH_KORU = new Set(['reading', 'captured', 'waiting', 'failed_kept']);

/**
 * **Cancel**, pressed for `clipId` on the confirmation in tab `tabId`. A
 * save still running here is told, and goes on from where it is. Otherwise
 * the record says what Cancel can do (TECHNICAL §7, "Cancel, by state"):
 * - nothing of the page is in Koru, and that is known: the record goes, and
 *   the confirmation closes;
 * - the record is finished: the answer has come, and the confirmation shows
 *   it again. A saved clip is never called cancelled (D16);
 * - Koru may have it (`unconfirmed`, `cancelling`, or `sending` after
 *   `commit`): nothing changes here. unsettled.mjs's `cancelFor` asks Koru
 *   again on a new port (D19) for the first two.
 *
 * Resolves to `asked`, `already` (a second press), `cancelled`, `finished`,
 * `none` (no record), or `later`.
 */
export async function cancelSave(deps, { clipId, tabId }) {
  const live = running.get(clipId);
  if (live) return { outcome: live.cancel() ? 'asked' : 'already' };
  const { store, page, words, log } = deps;
  const record = await store.get(clipId);
  if (!record) {
    await page.hide(tabId).catch(() => {});
    return { outcome: 'none' };
  }
  if (NOTHING_WITH_KORU.has(record.state) || (record.state === 'sending' && !record.commit_sent)) {
    await store.delete(clipId);
    log('cancelled', { clip_id: clipId, state: record.state });
    await page.hide(tabId).catch(() => {});
    return { outcome: 'cancelled' };
  }
  if (record.state === 'finished') {
    const view = words.forRecord(record);
    if (view) await page.show(tabId, view).catch(() => {});
    return { outcome: 'finished' };
  }
  log('cancel_later', { clip_id: clipId, state: record.state });
  return { outcome: 'later' };
}
