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
import { fitsInMessage, LIMITS, utf8 } from './framing.mjs';
import { buildBegin, buildCommit, buildHello, validateFromHelper } from './messages.mjs';
import {
  markShown,
  newRecord,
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
 * was last written, or `{ clip_id, state: 'not_scriptable' }` when the page
 * could not show the confirmation (the Koru panel says so, from a later
 * increment; nothing is recorded).
 */
export async function saveTab(deps, tab) {
  const { store, page, clock, words, identity, log } = deps;
  const clipId = deps.uuid();
  const clickSteady = clock.steady();
  let record = newRecord({ clipId, url: tab.url, title: tab.title ?? '', clickedAt: clock.now() });
  // Written before anything is shown (TECHNICAL §7).
  await store.put(record);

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
        recheck: [],
      }),
    );
    const showing = await bounded(
      page.show(tab.id, words.saving()).then(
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

    // Koru's answer to `hello`.
    const answer = await attempt.next();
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

    if (hello.kind === 'saved') {
      await write(toSaved(record, hello.message));
      await tell();
      return record;
    }

    // The page's reading.
    const reading = await capturing;
    if (reading.failed) {
      attempt.close();
      await write(toNothingKept(record, { reason: 'not_read' }));
      log('not_read', { clip_id: clipId });
      await tell();
      return record;
    }
    // Counted again as it is written (TECHNICAL §6): the same rules as the
    // capture, so what is stored, and later sent, is never over them.
    const { capture } = limitStored(processCapture(reading.raw, { locale: deps.locale }));
    record = toCaptured(record, capture);
    try {
      await store.put(record);
      kept = true;
    } catch {
      log('record_write_failed', { clip_id: clipId, state: 'captured' });
    }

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
    const begin = buildBegin({
      clipId,
      workspaceId: record.destination.workspace_id,
      clickedAt: record.clicked_at,
      kind: record.kind,
      url: record.url,
      title: record.title,
      siteName: record.facts.siteName,
      author: record.facts.author,
      published: record.facts.published,
      lang: record.facts.lang,
      dir: record.facts.dir,
      stillLoading: record.still_loading,
      textCut: record.text_cut,
      pictureCount: record.picture_count,
    });
    const failBeforeCommit = async (code) => {
      attempt.close();
      await write(
        kept ? toFailedKept(record, { code }) : toNothingKept(record, { reason: code }),
      );
      log('not_sent', { clip_id: clipId, code });
      await tell();
      return record;
    };
    if (!fitsInMessage(begin)) return await failBeforeCommit('too_large');
    // Counted once more as it leaves: a record over the limits (one written
    // by an older build, say) is never sent for the helper to refuse.
    const markdownBytes = utf8(record.markdown);
    const listBytes = utf8(JSON.stringify(record.picture_list));
    if (
      markdownBytes.length > LIMITS.maxMarkdownBytes ||
      listBytes.length > LIMITS.maxPictureListBytes
    ) {
      return await failBeforeCommit('too_large');
    }
    const parts = [
      ...chunkPart(clipId, 'markdown', markdownBytes),
      ...chunkPart(clipId, 'picture_list', listBytes),
    ];
    let sent = attempt.send(begin);
    for (const chunk of parts) sent = sent && attempt.send(chunk);
    if (!sent) return await failBeforeCommit(attempt.ended?.reason ?? 'port_lost');

    // `commit_sent` is on disk before `commit` leaves: from here Koru may publish.
    await write(withCommitSent(record));
    attempt.send(
      buildCommit({ clipId, sent: [], leftOut: record.left_out, closedEarly: false }),
    );

    for (;;) {
      const next = await attempt.next();
      if (next.kind === 'lost') {
        // Lost, or 90 seconds, after `commit`: unsettled (D18).
        await write(toUnconfirmed(record, { code: next.reason }));
        log('unconfirmed', { clip_id: clipId, code: next.reason });
        break;
      }
      const m = next.message;
      if (m.type === 'progress' && m.clip_id === clipId) continue;
      if (m.type === 'saved' && m.clip_id === clipId) {
        attempt.close();
        await write(toSaved(record, m));
        break;
      }
      attempt.close();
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
  }
}
