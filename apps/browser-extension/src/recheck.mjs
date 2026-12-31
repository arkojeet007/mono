// SPDX-License-Identifier: MPL-2.0

// Withdrawn saves, rechecked in turn (TECHNICAL §7 "Withdrawn records", §6
// "The answers in `rechecked`"; D19, D38). Every `hello` that may be answered
// with `ready`, whatever its port was opened for, carries the 20 withdrawn
// records checked longest ago. No port is ever opened only to recheck, since
// that would start Koru.

import { rechecked, toReturned } from './record.mjs';

/** How many withdrawn records one contact carries (contract §4). */
export const RECHECKS_PER_CONTACT = 20;

/** Longest unchecked first; between equals, the older save first. */
function byLastChecked(a, b) {
  return (
    (a.recheck_counter ?? 0) - (b.recheck_counter ?? 0) ||
    (a.clicked_at ?? 0) - (b.clicked_at ?? 0) ||
    (a.clip_id < b.clip_id ? -1 : a.clip_id > b.clip_id ? 1 : 0)
  );
}

/** The `recheck` entries for the next `hello` (as buildHello takes them): up to 20, longest unchecked first. */
export async function pickRechecks(store) {
  const withdrawn = await store.byState(['withdrawn']);
  return withdrawn
    .filter((record) => record.destination?.workspace_id && record.destination?.koru_store)
    .sort(byLastChecked)
    .slice(0, RECHECKS_PER_CONTACT)
    .map((record) => ({
      clipId: record.clip_id,
      workspaceId: record.destination.workspace_id,
      koruStore: record.destination.koru_store,
    }));
}

/**
 * What `ready.rechecked` says of each withdrawn record that was sent:
 * - `saved`: it turned up in Koru, and comes back as saved, listed with
 *   **Undo** and the needs-you mark (D19);
 * - `gone`, `never`: it was deleted in Koru since, or the Store it was sent
 *   to answers with authority that it never will: the record goes;
 * - `absent`, `elsewhere`: nothing is proved, and it stays, counted as
 *   checked now. **No `absent` ever deletes a record** (§20, fourth round).
 *
 * Answers for ids that were not sent are ignored. Resolves to the ids that
 * came back.
 */
export async function applyRechecked(deps, sent, answers) {
  const { store, log } = deps;
  const returned = [];
  if (!Array.isArray(answers) || answers.length === 0) return returned;
  const asked = new Set(sent.map((entry) => entry.clipId));
  const withdrawn = await store.byState(['withdrawn']);
  const counter = withdrawn.reduce((most, r) => Math.max(most, r.recheck_counter ?? 0), 0) + 1;
  for (const answer of answers) {
    if (!asked.has(answer.clip_id)) continue;
    asked.delete(answer.clip_id);
    const record = await store.get(answer.clip_id);
    if (record?.state !== 'withdrawn') continue;
    switch (answer.answer) {
      case 'saved':
        await store.put(toReturned(record, { workspace: answer.workspace }));
        returned.push(record.clip_id);
        break;
      case 'gone':
      case 'never':
        await store.delete(record.clip_id);
        break;
      default:
        await store.put(rechecked(record, counter));
        break;
    }
    log('rechecked', { clip_id: record.clip_id, answer: answer.answer });
  }
  return returned;
}
