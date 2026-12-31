// SPDX-License-Identifier: MPL-2.0

// Saves Koru may have: `unconfirmed` and `cancelling` (TECHNICAL §7, §8 "Koru
// does not answer", "Cancel"; D18, D19, D35, D38). Each is settled by a whole
// attempt on a new port: `hello` names the clip's destination and looks the
// clip up; if Koru has it, it is saved; if not, the page is sent again, which
// is harmless (section 10), or, after **Cancel**, the helper is told to stop.
//
// The rules every path here keeps:
// - **The page is discarded only when the person cancelled, or Koru holds
//   the clip** (or held it and it was deleted there since).
// - **While an attempt is unsettled the record never becomes `failed_kept`:**
//   a refusal leaves it `unconfirmed`, with the reason beside it.
// - **A clip is only ever sent to the Store and workspace it was first sent
//   to.** Another Koru answering sends nothing.
// - **One attempt sends `commit` at most once,** and only one attempt for a
//   clip runs at a time in this background.
//
// When: at once, then 5 s, 30 s and 2 minutes after (D18), then each time the
// browser starts or the panel opens. The later tries are kept by the
// browser's alarms (`alarms`, already in the manifest), so a try still
// happens after the background was stopped; while the background runs, a
// timer gives the exact delay and clears the alarm.
//
//   deps, as save.mjs's, and also:
//   deps.alarms  { create(name, whenMs), clear(name) }

import { deliver } from './kept.mjs';
import { buildCancel, buildCommit, buildHello } from './messages.mjs';
import { applyRechecked, pickRechecks } from './recheck.mjs';
import {
  stillUnconfirmed,
  toCancelling,
  toGone,
  toNothingKept,
  toSaved,
  toUnconfirmed,
  toWaiting,
  toWithdrawn,
  UNSETTLED,
  withUnseen,
} from './record.mjs';
import {
  cancelSave,
  isRunning,
  openAttempt,
  pageMessages,
  SAVE_DEADLINE_MS,
  saveTab,
} from './save.mjs';

/** After the try at once: the delays before each later try (D18). */
export const RETRY_AFTER_MS = Object.freeze([5_000, 30_000, 120_000]);

/** The prefix of a retry's alarm: `koru-retry:<clip id>:<step>`. */
export const ALARM_PREFIX = 'koru-retry:';

/**
 * The codes with which a Koru that was reached answers without finding the
 * clip: after **Cancel** nothing is proved, and the record is withdrawn
 * (D19; D35 for `unconfirmed`, TECHNICAL §7 "The same if another Koru
 * answers"). Any other code means no Koru could say, and **Cancelling…**
 * stays until one can.
 */
const ANSWERED_WITHOUT_IT = new Set(['unconfirmed', 'other_store', 'workspace_gone', 'needs_setup']);

/** The attempts running in this background, by clip id. */
const live = new Map();

/** Whether an attempt on `clipId` runs here, from this module or a save. */
export function isBusy(clipId) {
  return live.has(clipId) || isRunning(clipId);
}

/**
 * One whole attempt on an unsettled record. With `cancel`, the person pressed
 * **Cancel**; otherwise it is a try again. `tabId`, when the press came from
 * the confirmation: the result is drawn there too. Resolves to
 * `{ outcome, record }`, `record` as last written (null once deleted):
 * `saved`, `gone`, `withdrawn`, `cancelled` (deleted), `unconfirmed` or
 * `cancelling` (still unsettled), `settled` (nothing to do), `busy`.
 */
export function settle(deps, clipId, { cancel = false, tabId } = {}) {
  const running = live.get(clipId);
  if (running) {
    if (cancel) running.cancel();
    return running.done;
  }
  if (isRunning(clipId)) return Promise.resolve({ outcome: 'busy', record: null });
  const control = { cancel: () => false, done: null };
  control.done = attempt(deps, clipId, { cancel, tabId }, control).finally(() => {
    live.delete(clipId);
  });
  live.set(clipId, control);
  return control.done;
}

async function attempt(deps, clipId, { cancel, tabId }, control) {
  const { store, page, clock, words, identity, log } = deps;
  let record = await store.get(clipId);
  if (!record || !UNSETTLED.includes(record.state) || !record.destination) {
    return { outcome: 'settled', record: record ?? null };
  }

  const write = async (next) => {
    record = next;
    await store.put(next);
    return next;
  };
  let cancelling = record.state === 'cancelling';
  const startCancelling = async () => {
    if (record.state !== 'cancelling') await write(toCancelling(record));
    cancelling = true;
    log('cancelling', { clip_id: clipId, retry: true });
  };
  if (cancel) await startCancelling();

  // A press of Cancel while this attempt runs.
  let pressCancel;
  const pressed = new Promise((resolve) => {
    pressCancel = resolve;
  });
  let asked = cancelling;
  control.cancel = () => {
    if (asked) return false;
    asked = true;
    pressCancel({ kind: 'cancel' });
    return true;
  };

  const recheck = await pickRechecks(store).catch(() => []);
  const port = openAttempt(deps.connect);
  const deadline = clock.setTimeout(() => port.end('timeout'), SAVE_DEADLINE_MS);
  // The read in flight is kept across a press, so no answer is lost.
  let inFlight = null;
  const next = async () => {
    inFlight ??= port.next();
    const got = asked && cancelling ? await inFlight : await Promise.race([inFlight, pressed]);
    if (got.kind !== 'cancel') inFlight = null;
    return got;
  };

  // How it ends. Each writes before anything is shown.
  const finish = async (outcome, next) => {
    if (next !== undefined) await write(next);
    log('settle', { clip_id: clipId, outcome, code: record?.code ?? null });
    return { outcome, record };
  };
  const found = (saved) => finish('saved', withUnseen(toSaved(record, saved)));
  const gone = (cause) => finish('gone', withUnseen(toGone(record, { cause })));
  const withdraw = () => finish('withdrawn', toWithdrawn(record));
  const unsettled = (code) =>
    record.state === 'unconfirmed'
      ? finish('unconfirmed', stillUnconfirmed(record, { code }))
      : finish('cancelling');
  const deleted = async () => {
    await store.delete(clipId);
    record = null;
    log('settle', { clip_id: clipId, outcome: 'cancelled' });
    return { outcome: 'cancelled', record: null };
  };

  // After `cancel` went out on this port: what the helper answers.
  const cancelAnswer = async () => {
    for (;;) {
      const got = await next();
      if (got.kind === 'lost') return unsettled(got.reason);
      const m = got.message;
      if (m.type === 'progress' && m.clip_id === clipId) continue;
      if (m.type === 'saved' && m.clip_id === clipId) return found(m);
      if (m.type === 'cancelled' && m.clip_id === clipId) {
        // Only the Store's last answer lets a record go (P6): without
        // `final` an earlier request may still arrive.
        return m.final === true ? deleted() : withdraw();
      }
      // Koru held it and it was deleted there since: nothing is left to cancel.
      if (m.type === 'error' && m.code === 'clip_gone') return deleted();
      if (m.type === 'error' && m.code !== 'unconfirmed' && m.code !== 'koru_unavailable') {
        return withdraw();
      }
      return unsettled(m.type === 'error' ? m.code : 'protocol');
    }
  };

  let result;
  try {
    port.send(
      buildHello({
        extensionVersion: identity.extensionVersion,
        browser: identity.browser,
        purpose: 'save',
        clipId,
        workspaceId: record.destination.workspace_id,
        koruStore: record.destination.koru_store,
        recheck,
      }),
    );
    let got = await next();
    while (got.kind === 'cancel') {
      await startCancelling();
      got = await next();
    }
    result = await (async () => {
      if (got.kind === 'lost') return unsettled(got.reason);
      const m = got.message;
      if (m.type === 'ready') {
        await applyRechecked(deps, recheck, m.rechecked).catch(() => {
          log('record_write_failed', { clip_id: clipId, state: 'rechecked' });
        });
      }
      if (m.type === 'saved' && m.clip_id === clipId) return found(m);
      if (m.type === 'error' && m.code === 'clip_gone') return gone(m.cause);
      if (m.type !== 'ready' || m.state !== 'ready') {
        const code = m.type === 'error' ? m.code : m.type === 'ready' ? 'needs_setup' : 'protocol';
        if (asked && ANSWERED_WITHOUT_IT.has(code)) {
          await startCancelling();
          return withdraw();
        }
        return unsettled(code);
      }
      // Never to another Store or workspace than the first attempt's.
      if (
        m.koru_store !== record.destination.koru_store ||
        m.workspace?.id !== record.destination.workspace_id
      ) {
        if (asked) {
          await startCancelling();
          return withdraw();
        }
        return unsettled('other_store');
      }
      if (asked) {
        await startCancelling();
        port.send(buildCancel({ clipId }));
        return cancelAnswer();
      }

      // Not found: the page again, as a whole attempt.
      const { begin, parts, tooLarge } = pageMessages(record);
      if (tooLarge) return unsettled('too_large');
      let sent = port.send(begin);
      for (const chunk of parts) sent = sent && port.send(chunk);
      if (!sent) return unsettled(port.ended?.reason ?? 'port_lost');
      if (asked) {
        // Pressed while the page went out: `commit` is never sent.
        await startCancelling();
        port.send(buildCancel({ clipId }));
        return cancelAnswer();
      }
      // The record is `unconfirmed`: `commit_sent` is already on disk.
      port.send(buildCommit({ clipId, sent: [], leftOut: record.left_out, closedEarly: false }));
      for (;;) {
        const answer = await next();
        if (answer.kind === 'cancel') {
          await startCancelling();
          port.send(buildCancel({ clipId }));
          return cancelAnswer();
        }
        if (answer.kind === 'lost') return unsettled(answer.reason);
        const reply = answer.message;
        if (reply.type === 'progress' && reply.clip_id === clipId) continue;
        if (reply.type === 'saved' && reply.clip_id === clipId) return found(reply);
        // A refusal while an earlier attempt is unsettled is still
        // `unconfirmed`, never `failed_kept` (TECHNICAL §7).
        return unsettled(reply.type === 'error' ? reply.code : 'protocol');
      }
    })();
  } finally {
    clock.clearTimeout(deadline);
    port.close();
  }

  if (tabId !== undefined) {
    const view = result.record ? words.forRecord(result.record) : null;
    try {
      if (view) await page.show(tabId, view);
      else await page.hide(tabId);
    } catch {
      // The page is gone: the panel has it.
    }
  }
  return result;
}

/**
 * The tries of an unsettled record: one now, and while it stays unsettled,
 * one after each of RETRY_AFTER_MS. `step` 0 is the try at once.
 */
export async function retryFrom(deps, clipId, step = 0) {
  const result = await settle(deps, clipId).catch((error) => {
    deps.log('settle_failed', { clip_id: clipId, name: error?.name ?? 'Error' });
    return { outcome: 'failed', record: null };
  });
  const still = result.outcome === 'unconfirmed' || result.outcome === 'cancelling';
  if (still && step < RETRY_AFTER_MS.length) schedule(deps, clipId, step + 1);
  return result;
}

/** The timers of this background, by alarm name. */
const timers = new Map();

function schedule(deps, clipId, step) {
  const delay = RETRY_AFTER_MS[step - 1];
  const name = `${ALARM_PREFIX}${clipId}:${step}`;
  const earlier = timers.get(name);
  if (earlier !== undefined) deps.clock.clearTimeout(earlier);
  deps.alarms.create(name, deps.clock.now() + delay);
  const timer = deps.clock.setTimeout(() => {
    timers.delete(name);
    deps.alarms.clear(name);
    retryFrom(deps, clipId, step);
  }, delay);
  timers.set(name, timer);
}

/**
 * An alarm went off. It is one of ours if it names a retry; this background
 * may have been stopped and started since it was set, and then no timer of
 * its own is left to run it.
 */
export function onAlarm(deps, name) {
  if (typeof name !== 'string' || !name.startsWith(ALARM_PREFIX)) return null;
  const [clipId, step] = name.slice(ALARM_PREFIX.length).split(':');
  const timer = timers.get(name);
  if (timer !== undefined) {
    timers.delete(name);
    deps.clock.clearTimeout(timer);
  }
  return retryFrom(deps, clipId, Number(step));
}

/** A save, and if it ended unsettled, its tries (D18). */
export async function saveAndSettle(deps, tab) {
  const result = await saveTab(deps, tab);
  if (result && UNSETTLED.includes(result.state)) retryFrom(deps, result.clip_id, 0);
  return result;
}

/**
 * The background has just started, and no save of its own is running: each
 * record a stopped one left mid-save goes on as its state says (TECHNICAL §7,
 * "If the background restarts here"):
 * - `reading`: the page's script answered the background that stopped, so
 *   nothing was kept: *not saved, nothing kept*, not yet shown;
 * - `captured` with no destination: the time since the click can no longer
 *   be measured, so nothing can fix one. It waits, and the panel asks (D14);
 * - `captured` with a destination, or `sending` before `commit`: sent again;
 * - `sending` after `commit`: unsettled, so `unconfirmed`, and tried.
 */
export async function recover(deps) {
  const orphans = await deps.store.byState(['reading', 'captured', 'sending']);
  const started = [];
  for (const record of orphans) {
    const clipId = record.clip_id;
    if (isBusy(clipId)) continue;
    if (record.state === 'sending' && record.commit_sent === true) {
      await deps.store.put(toUnconfirmed(record, { code: 'restart' }));
      deps.log('unconfirmed', { clip_id: clipId, code: 'restart' });
      started.push(retryFrom(deps, clipId, 0));
    } else if (record.state === 'reading') {
      await deps.store.put(toNothingKept(record, { reason: 'restart' }));
      deps.log('not_read', { clip_id: clipId, code: 'restart' });
    } else if (!record.destination) {
      await deps.store.put(toWaiting(record, { reason: 'destination' }));
      deps.log('not_sent', { clip_id: clipId, code: 'destination' });
    } else {
      started.push(deliverAndSettle(deps, clipId));
    }
  }
  return Promise.all(started);
}

/**
 * A kept page sent on (kept.mjs), and if it ended unsettled, its tries
 * (D18): an unanswered `commit` is tried at once and on the schedule, and an
 * unanswered Cancel after it is asked again from 5 seconds.
 */
export async function deliverAndSettle(deps, clipId, options = {}) {
  const result = await deliver(deps, clipId, options).catch((error) => {
    deps.log('deliver_failed', { clip_id: clipId, name: error?.name ?? 'Error' });
    return { outcome: 'failed', record: null };
  });
  if (result.outcome === 'unconfirmed') retryFrom(deps, clipId, 0);
  if (result.outcome === 'cancelling') schedule(deps, clipId, 1);
  return result;
}

/**
 * The browser has started, or the panel has opened: each unsettled record is
 * tried once (D18). Resolves when every try has ended.
 */
export async function tryEachUnsettled(deps) {
  const records = await deps.store.byState(UNSETTLED);
  return Promise.all(
    records.filter((r) => !isBusy(r.clip_id)).map((r) => settle(deps, r.clip_id)),
  );
}

/**
 * **Try again**, from the confirmation or a row of the panel: a save Koru may
 * have is settled (above); a kept page is sent to its destination, or, if it
 * never had one, Koru is asked and the panel asks the person (kept.mjs, D14).
 */
export async function tryAgain(deps, clipId, { tabId } = {}) {
  const record = await deps.store.get(clipId);
  if (record && UNSETTLED.includes(record.state)) return settle(deps, clipId, { tabId });
  if (record && (record.state === 'failed_kept' || record.state === 'waiting')) {
    return deliverAndSettle(deps, clipId, { tabId });
  }
  return { outcome: 'settled', record: record ?? null };
}

/**
 * **Cancel**, from the confirmation or a row of the panel. A save still
 * running here, or a record with nothing in Koru, is save.mjs's; a record
 * Koru may have is cancelled on a new port (D19).
 */
export async function cancelFor(deps, { clipId, tabId }) {
  if (isRunning(clipId)) return cancelSave(deps, { clipId, tabId });
  const record = await deps.store.get(clipId);
  if (record && UNSETTLED.includes(record.state)) {
    const result = await settle(deps, clipId, { cancel: true, tabId });
    // No Koru could be reached: *Cancelling…* until one can, asked again
    // at 5 s, 30 s and 2 minutes, then at browser start and panel open.
    if (result.outcome === 'cancelling') schedule(deps, clipId, 1);
    return result;
  }
  return cancelSave(deps, { clipId, tabId });
}
