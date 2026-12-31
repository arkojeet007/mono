// SPDX-License-Identifier: MPL-2.0

// D30: a retry whose answer is an earlier try's result (`saved` with
// `replayed`, no counts) is worded from the record's own summary, so the
// person sees what the first try kept. In slice 1 that is no picture at all
// (D29): the helper counts every picture the article had as missing, and so
// does the replay (corrected in Increment 10, found by hand in S7 and S8).

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { toSaved } from '../src/record.mjs';
import { makeWords } from '../src/words.mjs';
import { englishGetMessage } from './helpers.mjs';

const WORKSPACE = { id: '44444444-4444-4444-8444-444444444444', name: 'Reading' };

/** A record left unconfirmed by a lost answer: 10 pictures, 1 not kept. */
function lostAnswer() {
  return {
    clip_id: '0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d',
    state: 'unconfirmed',
    kind: 'article',
    title: 'A headline',
    words: 2400,
    still_loading: false,
    summary: { kind: 'article', pictures_total: 10, pictures_missing: 1, text_cut: false },
    destination: { workspace_id: WORKSPACE.id, workspace_name: WORKSPACE.name },
  };
}

const replayed = {
  type: 'saved',
  clip_id: '0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d',
  workspace: WORKSPACE,
  missing: [],
  replayed: true,
};

test('a replayed save reads Saved with parts missing, with the first try\'s numbers', () => {
  const saved = toSaved(lostAnswer(), replayed);
  assert.equal(saved.outcome, 'saved_missing');
  // The first try kept none of the 10 (D29), and its answer would have said so.
  assert.deepEqual(saved.result, {
    workspace: WORKSPACE,
    pictures_kept: 0,
    pictures_total: 10,
    missing: [{ reason: 'pictures', count: 10 }],
    replayed: true,
  });
  assert.deepEqual(saved.summary, lostAnswer().summary, 'the summary is the first try\'s, unchanged');

  const view = makeWords(englishGetMessage(), { locale: 'en', dir: 'ltr' }).forRecord(saved);
  assert.equal(view.title, 'Saved with parts missing');
  assert.deepEqual(view.reasons, ['10 of 10 pictures could not be kept.']);
  assert.doesNotMatch(view.detail, /pictures/);
});

test('a replayed save says what the helper\'s own answer to the first try said (D29, D30)', () => {
  // The helper's `saved` for a fresh slice-1 save of the same page.
  const fresh = toSaved(lostAnswer(), {
    ...replayed,
    replayed: false,
    pictures_kept: 0,
    pictures_total: 10,
    missing: [{ reason: 'pictures', count: 10 }],
  });
  const again = toSaved(lostAnswer(), replayed);
  const words = makeWords(englishGetMessage(), { locale: 'en', dir: 'ltr' });
  assert.deepEqual(words.forRecord(again).reasons, words.forRecord(fresh).reasons);
  assert.equal(again.outcome, fresh.outcome);
});

test('a replayed save with nothing missing reads Saved: no pictures, nothing cut', () => {
  const record = lostAnswer();
  record.summary = { kind: 'article', pictures_total: 0, pictures_missing: 0, text_cut: false };
  const saved = toSaved(record, replayed);
  assert.equal(saved.outcome, 'saved');
  assert.equal(saved.result.pictures_kept, 0);
  // With pictures, slice 1 kept none of them: never plain Saved.
  record.summary = { kind: 'article', pictures_total: 3, pictures_missing: 0, text_cut: false };
  assert.equal(toSaved(record, replayed).outcome, 'saved_missing');
});

test('a replayed save keeps the reasons the record knows: cut text, still loading', () => {
  const record = lostAnswer();
  record.summary = { kind: 'article', pictures_total: 0, pictures_missing: 0, text_cut: true };
  record.still_loading = true;
  const saved = toSaved(record, replayed);
  assert.deepEqual(
    saved.result.missing.map((m) => m.reason),
    ['text', 'still_loading'],
  );
});

test('a first try\'s own counts still win when it is not replayed', () => {
  const saved = toSaved(lostAnswer(), { ...replayed, replayed: false, pictures_kept: 10, pictures_total: 10 });
  assert.equal(saved.outcome, 'saved');
  assert.equal(saved.summary.pictures_missing, 0);
});

test('a replayed save of a cut text reads as the design\'s state 4, from the first try\'s record', () => {
  const record = lostAnswer();
  record.summary = { kind: 'article', pictures_total: 0, pictures_missing: 0, text_cut: true };
  record.text_cut = true;
  const saved = toSaved(record, replayed);
  assert.equal(saved.outcome, 'saved_missing');
  const view = makeWords(englishGetMessage(), { locale: 'en', dir: 'ltr' }).forRecord(saved);
  assert.equal(view.title, 'Saved with parts missing');
  assert.deepEqual(view.reasons, ['The page was too long, and the end of its text could not be kept.']);
  // The words counted are not the page's: the line says only where it went.
  assert.equal(view.detail, 'in Reading');
});
