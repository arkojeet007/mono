// SPDX-License-Identifier: MPL-2.0

// Kept pages that go on later (TECHNICAL §6 "When Koru's answer fixes the
// destination", §7 `captured`, `waiting`, `failed_kept`, §8 "If Koru has not
// answered in 15 seconds", "Koru cannot write the clip"; D14).
//
// - `askKoru`: which workspace Koru would use for a page that has no
//   destination. A `hello`, its answer, and the port closes: **nothing of the
//   page is sent.**
// - `deliver`: one whole attempt that sends a kept page to its destination.
//   A page that never had a destination is not sent: Try again asks Koru, and
//   the record waits for the person (D14). With `chosen`, the person answered
//   the panel's question, and the page goes to the workspace that question
//   named, which becomes its destination; it is never sent anywhere else.
//
// The rules of unsettled.mjs hold here too. A kept page had no unsettled
// attempt before this one, so a refusal before `commit` is settled: the record
// is `failed_kept` (*Not saved*, page kept). A lost answer after `commit` is
// `unconfirmed`, and unsettled.mjs takes it from there.

import { buildCancel, buildCommit, buildHello } from './messages.mjs';
import { applyRechecked, pickRechecks } from './recheck.mjs';
import {
  toCancelling,
  toFailedKept,
  toSaved,
  toSending,
  toUnconfirmed,
  toWaiting,
  withCommitSent,
  withDestination,
  withUnseen,
} from './record.mjs';
import {
  claimRunning,
  openAttempt,
  pageMessages,
  releaseRunning,
  SAVE_DEADLINE_MS,
} from './save.mjs';

/** The states of a kept page with nothing in Koru, which may be sent on. */
export const KEPT = Object.freeze(['captured', 'waiting', 'failed_kept']);

/** Whether `record` is a kept page that may be sent: nothing of it is with Koru. */
export function isKept(record) {
  return (
    record !== null &&
    record !== undefined &&
    (KEPT.includes(record.state) || (record.state === 'sending' && record.commit_sent !== true))
  );
}

/**
 * Whether `record` waits for the person to be shown a workspace (D14): a kept
 * page with no destination, which Koru could not place at the click or which
 * Koru was not set up for. Its question is the panel's (panel use 2).
 */
export function needsAsking(record) {
  return record?.state === 'waiting' && !record.destination;
}

/**
 * Asks Koru which workspace it would use for `clipId`, on a port of its own,
 * and sends nothing of the page. Resolves to:
 * - `{ kind: 'named', target }`, `target` being `{ workspace_id,
 *   workspace_name, koru_store }`: the workspace now in front;
 * - `{ kind: 'saved', message }`: Koru has this clip already;
 * - `{ kind: 'none', code }`: Koru could not say (not reached, not set up).
 */
export async function askKoru(deps, clipId) {
  const { clock, identity, store, log } = deps;
  const recheck = await pickRechecks(store).catch(() => []);
  const port = openAttempt(deps.connect);
  const deadline = clock.setTimeout(() => port.end('timeout'), SAVE_DEADLINE_MS);
  try {
    port.send(
      buildHello({
        extensionVersion: identity.extensionVersion,
        browser: identity.browser,
        purpose: 'save',
        clipId,
        recheck,
      }),
    );
    const got = await port.next();
    if (got.kind === 'lost') return { kind: 'none', code: got.reason };
    const m = got.message;
    if (m.type === 'ready') {
      await applyRechecked(deps, recheck, m.rechecked).catch(() => {
        log('record_write_failed', { clip_id: clipId, state: 'rechecked' });
      });
      if (m.state !== 'ready') return { kind: 'none', code: 'needs_setup' };
      return {
        kind: 'named',
        target: {
          workspace_id: m.workspace.id,
          workspace_name: m.workspace.name,
          koru_store: m.koru_store,
        },
      };
    }
    if (m.type === 'saved' && m.clip_id === clipId) return { kind: 'saved', message: m };
    return { kind: 'none', code: m.type === 'error' ? m.code : 'protocol' };
  } finally {
    clock.clearTimeout(deadline);
    port.close();
  }
}

/** Two targets name the same workspace in the same Store. */
export function sameTarget(a, b) {
  return (
    Boolean(a) &&
    Boolean(b) &&
    a.workspace_id === b.workspace_id &&
    a.koru_store === b.koru_store
  );
}

/**
 * One attempt for a kept page. `chosen`: the target the person was shown and
 * accepted in the panel. `tabId`: the confirmation the press came from, which
 * shows the result. Resolves to `{ outcome, record, target? }`, `record` as
 * last written (null once deleted):
 * - `saved`; `failed` (*Not saved*, page kept); `unconfirmed`, `cancelling`
 *   (Koru may have it: unsettled.mjs goes on); `cancelled` (deleted);
 * - `ask`, with `target`: no destination, and Koru named a workspace; nothing
 *   was sent, and the record waits for the person;
 * - `not_asked`: no destination, and Koru could not say;
 * - `settled` (nothing to send), `busy`, `refused` (`chosen` for a page whose
 *   destination is another).
 */
export async function deliver(deps, clipId, { chosen, tabId } = {}) {
  let pressCancel;
  const pressed = new Promise((resolve) => {
    pressCancel = resolve;
  });
  let asked = false;
  const control = {
    cancel() {
      if (asked) return false;
      asked = true;
      pressCancel({ kind: 'cancel' });
      return true;
    },
  };
  if (!claimRunning(clipId, control)) return { outcome: 'busy', record: null };
  try {
    const result = await attempt(deps, clipId, { chosen, tabId }, pressed, () => asked);
    if (tabId !== undefined) await showResult(deps, tabId, result);
    return result;
  } finally {
    releaseRunning(clipId, control);
  }
}

async function showResult(deps, tabId, result) {
  // A question is the panel's: the confirmation closes, and the panel asks.
  const view = result.record && result.outcome !== 'ask' ? deps.words.forRecord(result.record) : null;
  try {
    if (view) await deps.page.show(tabId, view);
    else await deps.page.hide(tabId);
  } catch {
    // The page is gone: the panel has it.
  }
}

async function attempt(deps, clipId, { chosen, tabId }, pressed, cancelAsked) {
  const { store, clock, identity, log } = deps;
  let record = await store.get(clipId);
  if (!isKept(record)) return { outcome: 'settled', record: record ?? null };

  const write = async (next) => {
    record = next;
    await store.put(next);
    return next;
  };
  // A result that came while the person was not looking at a confirmation is
  // listed until a panel has shown it (Q12).
  const unseen = (next) => (tabId === undefined ? withUnseen(next) : next);
  // Nothing of the page is with Koru, and that is known: Cancel lets it go.
  const deleted = async () => {
    await store.delete(clipId);
    log('cancelled', { clip_id: clipId, state: record.state });
    record = null;
    return { outcome: 'cancelled', record: null };
  };
  const failed = async (code, cause) => {
    let next;
    if (record.state === 'failed_kept') {
      next = { ...record, code };
      if (cause !== undefined) next.cause = cause;
      else delete next.cause;
    } else {
      next = toFailedKept(record, { code, cause });
    }
    await write(next);
    log('not_saved', { clip_id: clipId, code });
    return { outcome: 'failed', record };
  };

  // No destination: nothing goes anywhere until the person is shown where.
  if (!record.destination) {
    if (!chosen) {
      const answer = await Promise.race([askKoru(deps, clipId), pressed]);
      if (answer.kind === 'cancel' || cancelAsked()) return deleted();
      if (answer.kind === 'saved') {
        await write(unseen(toSaved(record, answer.message)));
        return { outcome: 'saved', record };
      }
      if (answer.kind === 'named') {
        if (record.state !== 'waiting') {
          await write(toWaiting(record, { reason: 'destination', proposed: answer.target }));
        }
        log('ask', { clip_id: clipId });
        return { outcome: 'ask', record, target: answer.target };
      }
      if (record.state === 'failed_kept') await write({ ...record, code: answer.code });
      log('not_asked', { clip_id: clipId, code: answer.code });
      return { outcome: 'not_asked', record };
    }
    await write(
      withDestination(record, {
        workspaceId: chosen.workspace_id,
        workspaceName: chosen.workspace_name,
        koruStore: chosen.koru_store,
      }),
    );
  } else if (chosen && !sameTarget(chosen, record.destination)) {
    return { outcome: 'refused', record };
  }
  const destination = record.destination;

  const recheck = await pickRechecks(store).catch(() => []);
  const port = openAttempt(deps.connect);
  const deadline = clock.setTimeout(() => port.end('timeout'), SAVE_DEADLINE_MS);
  // The read in flight is kept across a press, so no answer is lost.
  let inFlight = null;
  const next = async () => {
    inFlight ??= port.next();
    const got =
      record?.state === 'cancelling' ? await inFlight : await Promise.race([inFlight, pressed]);
    if (got.kind !== 'cancel') inFlight = null;
    return got;
  };
  try {
    port.send(
      buildHello({
        extensionVersion: identity.extensionVersion,
        browser: identity.browser,
        purpose: 'save',
        clipId,
        workspaceId: destination.workspace_id,
        koruStore: destination.koru_store,
        recheck,
      }),
    );
    const got = await next();
    if (got.kind === 'cancel') return await deleted();
    if (got.kind === 'lost') return await failed(got.reason);
    const m = got.message;
    if (m.type === 'ready') {
      await applyRechecked(deps, recheck, m.rechecked).catch(() => {
        log('record_write_failed', { clip_id: clipId, state: 'rechecked' });
      });
    }
    if (m.type === 'saved' && m.clip_id === clipId) {
      await write(unseen(toSaved(record, m)));
      return { outcome: 'saved', record };
    }
    if (m.type === 'error') return await failed(m.code, m.cause);
    if (m.type !== 'ready') return await failed('protocol');
    if (m.state !== 'ready') return await failed('needs_setup');
    // Never to another Store or workspace than the destination.
    if (m.koru_store !== destination.koru_store || m.workspace?.id !== destination.workspace_id) {
      return await failed('other_store');
    }
    if (cancelAsked()) return await deleted();

    await write(toSending(record));
    const { begin, parts, tooLarge } = pageMessages(record);
    if (tooLarge) return await failed('too_large');
    let sent = port.send(begin);
    for (const chunk of parts) sent = sent && port.send(chunk);
    if (!sent) return await failed(port.ended?.reason ?? 'port_lost');
    if (cancelAsked()) {
      // Pressed before `commit`: nothing can be published, and that is known.
      port.close();
      return await deleted();
    }
    // `commit_sent` is on disk before `commit` leaves: from here Koru may publish.
    await write(withCommitSent(record));
    port.send(buildCommit({ clipId, sent: [], leftOut: record.left_out, closedEarly: false }));

    for (;;) {
      const answer = await next();
      if (answer.kind === 'cancel') {
        await write(toCancelling(record));
        port.send(buildCancel({ clipId }));
        log('cancelling', { clip_id: clipId, commit_sent: true });
        continue;
      }
      const cancelling = record.state === 'cancelling';
      if (answer.kind === 'lost') {
        if (cancelling) {
          log('cancel_unanswered', { clip_id: clipId, code: answer.reason });
          return { outcome: 'cancelling', record };
        }
        await write(toUnconfirmed(record, { code: answer.reason }));
        log('unconfirmed', { clip_id: clipId, code: answer.reason });
        return { outcome: 'unconfirmed', record };
      }
      const reply = answer.message;
      if (reply.type === 'progress' && reply.clip_id === clipId) continue;
      if (reply.type === 'saved' && reply.clip_id === clipId) {
        // From `cancelling` too: Koru had it, and says so (D16).
        await write(unseen(toSaved(record, reply)));
        return { outcome: 'saved', record };
      }
      if (cancelling && reply.type === 'cancelled' && reply.clip_id === clipId) return await deleted();
      if (cancelling && reply.type === 'error' && reply.code !== 'unconfirmed') return await deleted();
      if (cancelling) {
        log('cancel_unanswered', {
          clip_id: clipId,
          code: reply.type === 'error' ? reply.code : 'protocol',
        });
        return { outcome: 'cancelling', record };
      }
      if (reply.type === 'error' && reply.code !== 'unconfirmed') {
        // Settled: this attempt published nothing and never will.
        return await failed(reply.code, reply.cause);
      }
      const code = reply.type === 'error' ? reply.code : 'protocol';
      await write(toUnconfirmed(record, { code }));
      log('unconfirmed', { clip_id: clipId, code });
      return { outcome: 'unconfirmed', record };
    }
  } finally {
    clock.clearTimeout(deadline);
    port.close();
  }
}
