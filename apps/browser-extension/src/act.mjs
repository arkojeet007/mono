// SPDX-License-Identifier: MPL-2.0

// Open in Koru and Undo (TECHNICAL §6 and §8 "Undo, and Open in Koru"; D11,
// D13, D39). Each is one `hello` with a `purpose` on a port of its own: one
// answer, and nothing else is sent on that port.
//
// - `opened`: Koru accepted the request; the window follows by itself.
// - `undone`: the clip is in Koru's Trash. The record goes (D11), and the
//   confirmation says "Moved to Koru's Trash" and fades; both buttons go
//   (S3), Open in Koru having no record left to name the clip by.
// - `clip_gone`: deleted in Koru since. The record goes and the page says
//   which: in Trash, or no longer in Koru (D13).
// - Anything else: nothing was done. The record and the buttons stay, and
//   pressing again asks again. Where nothing is known to have been done
//   (`unconfirmed`, `koru_unavailable`, a lost port or no answer), one
//   sentence above the buttons says "Koru did not answer. Try again."
//   `other_store` and an answer an action never gets have no words yet.
//
// `deps` is save.mjs's: store, page, connect, clock, words, identity, log.

import { buildHello } from './messages.mjs';
import { openAttempt } from './save.mjs';

/** Koru gets 15 seconds to answer at all and 30 for the Store (R11). */
export const ACTION_DEADLINE_MS = 60_000;

const PURPOSES = new Set(['open', 'undo']);

/** The answers that leave nothing known to have been done: one sentence says so. */
const NOT_DONE = new Set(['unconfirmed', 'koru_unavailable']);

/** A record an action may name: saved, with the Store and workspace it went to. */
function actionable(record) {
  return (
    record?.state === 'finished' &&
    typeof record.outcome === 'string' &&
    record.outcome.startsWith('saved') &&
    record.result?.workspace?.id !== undefined
  );
}

/** One answer, by the deadline: `{ kind: 'message', message }` or `{ kind: 'lost', reason }`. */
async function oneAnswer(deps, attempt) {
  const timer = deps.clock.setTimeout(() => attempt.end('timeout'), ACTION_DEADLINE_MS);
  try {
    return await attempt.next();
  } finally {
    deps.clock.clearTimeout(timer);
    attempt.close();
  }
}

/**
 * Press `purpose` ('open' or 'undo') for the record `clipId`, shown in tab
 * `tabId`. Resolves to what came of it: `opened`, `undone`, `gone`, or
 * `nothing` with the code (nothing was done).
 */
export async function act(deps, { clipId, purpose, tabId }) {
  const { store, page, words, identity, log } = deps;
  if (!PURPOSES.has(purpose)) return { outcome: 'nothing', code: 'protocol' };
  const record = await store.get(clipId);
  if (!actionable(record)) return { outcome: 'nothing', code: 'no_record' };

  const attempt = openAttempt(deps.connect);
  attempt.send(
    buildHello({
      extensionVersion: identity.extensionVersion,
      browser: identity.browser,
      purpose,
      clipId,
      workspaceId: record.destination?.workspace_id ?? record.result.workspace.id,
      koruStore: record.destination?.koru_store,
      recheck: [],
    }),
  );
  const answer = await oneAnswer(deps, attempt);

  const show = async (view) => {
    // From the panel there is no page: the panel words the outcome itself.
    if (!view || tabId === undefined) return;
    try {
      await page.show(tabId, view);
    } catch {
      // The page is gone; the outcome is in the record, or the record is gone.
    }
  };

  const m = answer.kind === 'message' ? answer.message : null;
  const expected = purpose === 'open' ? 'opened' : 'undone';
  if (m?.type === expected && m.clip_id === clipId) {
    log(expected, { clip_id: clipId });
    if (purpose === 'open') {
      await show(words.forRecord(record));
      return { outcome: 'opened' };
    }
    await store.delete(clipId);
    await show(words.afterUndo());
    return { outcome: 'undone' };
  }
  if (m?.type === 'error' && m.code === 'clip_gone' && m.clip_id === clipId) {
    log('clip_gone', { clip_id: clipId, cause: m.cause ?? null });
    await store.delete(clipId);
    await show(words.gone(m.cause));
    return { outcome: 'gone', cause: m.cause ?? null };
  }
  // Nothing was done: the button stays.
  const code = m?.type === 'error' ? m.code : m ? 'protocol' : answer.reason;
  log('not_acted', { clip_id: clipId, purpose, code });
  const unknown = !m || NOT_DONE.has(code);
  await show(unknown ? words.notDone(words.forRecord(record)) : words.forRecord(record));
  return { outcome: 'nothing', code };
}
