// SPDX-License-Identifier: MPL-2.0

// Open in Koru and Undo (S3; D11, D13, D39): one `hello` with a `purpose` on a
// port of its own, one answer, and what each answer does to the record and
// the confirmation. A clip is saved first, as the person would have.

import assert from 'node:assert/strict';
import { describe, test } from 'node:test';

import { ACTION_DEADLINE_MS, act } from '../src/act.mjs';
import { validateFromExtension } from '../src/messages.mjs';
import { saveTab } from '../src/save.mjs';
import { MemoryStore } from '../src/store.mjs';
import { makeWords } from '../src/words.mjs';
import { articleReading, englishGetMessage, fakeClock, fakeHelper, fakePage } from './helpers.mjs';

const CLIP = '0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d';
const WORKSPACE = { id: '44444444-4444-4444-8444-444444444444', name: 'Reading' };
const STORE_ID = 'store-6f6f6f6f6f6f6f6f';
const TAB = { id: 7, url: 'https://example.org/a/b', title: 'A headline - Example' };

/** Saves, then answers each action with `onAction(hello, port)`. */
function helperWith(onAction) {
  return (m, port) => {
    if (m.type === 'hello' && (m.purpose ?? 'save') === 'save') {
      port.reply({
        type: 'ready',
        protocol: 1,
        koru_version: '0.0.0-dev',
        state: 'ready',
        koru_store: STORE_ID,
        workspace: WORKSPACE,
        settled_for_ms: 42000,
        rechecked: [],
      });
    } else if (m.type === 'hello') {
      onAction(m, port);
    } else if (m.type === 'commit') {
      port.reply({
        type: 'saved',
        clip_id: m.clip_id,
        workspace: WORKSPACE,
        pictures_kept: 0,
        pictures_total: 0,
        missing: [],
        replayed: false,
      });
    }
  };
}

async function saved(onAction) {
  const store = new MemoryStore();
  const helper = fakeHelper(helperWith(onAction), store);
  const page = fakePage(articleReading(), { store });
  const clock = fakeClock();
  const deps = {
    store,
    page,
    connect: helper.connect,
    clock,
    uuid: () => CLIP,
    words: makeWords(englishGetMessage(), { locale: 'en', dir: 'ltr' }),
    identity: { extensionVersion: '0.1.0', browser: 'chrome' },
    locale: 'en',
    log: () => {},
  };
  const record = await saveTab(deps, TAB);
  assert.equal(record.outcome, 'saved');
  return { store, helper, page, clock, deps };
}

const actions = (view) => (view.actions ?? []).map((a) => a.action);
const press = (deps, purpose) => act(deps, { clipId: CLIP, purpose, tabId: TAB.id });
/** The messages sent on the action's port: the save's came first. */
const actionMessages = (helper) =>
  helper.sent.map((s) => s.message).filter((m) => m.purpose && m.purpose !== 'save');

describe('the confirmation of a saved clip', () => {
  test('offers Open in Koru and Undo, in that order, for its clip', async () => {
    const { page } = await saved(() => {});
    const last = page.shown.at(-1);
    assert.equal(last.title, 'Saved to Web clips');
    assert.equal(last.clip_id, CLIP);
    assert.deepEqual(
      last.actions.map((a) => a.label),
      ['Open in Koru', 'Undo'],
    );
  });
});

describe('one hello, one answer (D39)', () => {
  test('the hello names the clip, its workspace and its Store, and nothing follows it', async () => {
    const { helper, deps } = await saved((m, port) => port.reply({ type: 'opened', clip_id: m.clip_id }));
    await press(deps, 'open');
    const sent = actionMessages(helper);
    assert.equal(sent.length, 1);
    const [hello] = sent;
    assert.equal(validateFromExtension(hello).ok, true);
    assert.deepEqual(
      { purpose: hello.purpose, clip: hello.clip_id, w: hello.workspace_id, s: hello.koru_store },
      { purpose: 'open', clip: CLIP, w: WORKSPACE.id, s: STORE_ID },
    );
    assert.equal(helper.port().open(), false, 'the port is closed after the answer');
  });
});

describe('Open in Koru', () => {
  test('opened: the record and the confirmation stay as they were', async () => {
    const { store, page, deps } = await saved((m, port) =>
      port.reply({ type: 'opened', clip_id: m.clip_id }),
    );
    const before = await store.get(CLIP);
    assert.deepEqual(await press(deps, 'open'), { outcome: 'opened' });
    assert.deepEqual(await store.get(CLIP), before);
    assert.deepEqual(actions(page.shown.at(-1)), ['open', 'undo']);
  });

  test('a clip in Trash: the page says so, and the record goes (D13)', async () => {
    const { store, page, deps } = await saved((m, port) =>
      port.reply({ type: 'error', clip_id: m.clip_id, code: 'clip_gone', cause: 'trash' }),
    );
    assert.deepEqual(await press(deps, 'open'), { outcome: 'gone', cause: 'trash' });
    assert.equal(await store.get(CLIP), undefined);
    const last = page.shown.at(-1);
    assert.equal(last.title, "This page is in Koru's Trash");
    assert.deepEqual(actions(last), []);
  });

  test('removed for good: no longer in Koru', async () => {
    const { page, deps } = await saved((m, port) =>
      port.reply({ type: 'error', clip_id: m.clip_id, code: 'clip_gone', cause: 'removed' }),
    );
    await press(deps, 'open');
    assert.equal(page.shown.at(-1).title, 'This page is no longer in Koru');
  });
});

describe('Undo', () => {
  test('undone: the record goes (D11), one sentence says where, and it fades (S3)', async () => {
    const { store, page, deps } = await saved((m, port) =>
      port.reply({ type: 'undone', clip_id: m.clip_id }),
    );
    assert.deepEqual(await press(deps, 'undo'), { outcome: 'undone' });
    assert.equal(await store.get(CLIP), undefined);
    assert.deepEqual(store.writes.at(-1), { deleted: CLIP });
    const last = page.shown.at(-1);
    assert.equal(last.title, "Moved to Koru's Trash");
    assert.deepEqual(last.reasons, []);
    assert.equal(last.detail, null, 'one sentence only');
    assert.equal(last.settled, true, 'it fades on the usual timer');
    assert.deepEqual(actions(last), []);
  });

  for (const code of ['unconfirmed', 'koru_unavailable']) {
    for (const purpose of ['open', 'undo']) {
      test(`${code} on ${purpose}: nothing is known done; the buttons stay, under one sentence`, async () => {
        const { store, page, deps } = await saved((m, port) =>
          port.reply({ type: 'error', clip_id: m.clip_id, code }),
        );
        const before = await store.get(CLIP);
        assert.deepEqual(await press(deps, purpose), { outcome: 'nothing', code });
        assert.deepEqual(await store.get(CLIP), before);
        const last = page.shown.at(-1);
        assert.deepEqual(actions(last), ['open', 'undo']);
        assert.equal(last.title, 'Saved to Web clips', 'the view as it was');
        assert.equal(last.notice, 'Koru did not answer. Try again.');
      });
    }
  }

  test('other_store: nothing was done, the buttons stay, and there are no words for it yet', async () => {
    const { store, page, deps } = await saved((m, port) =>
      port.reply({ type: 'error', clip_id: m.clip_id, code: 'other_store' }),
    );
    const before = await store.get(CLIP);
    assert.deepEqual(await press(deps, 'undo'), { outcome: 'nothing', code: 'other_store' });
    assert.deepEqual(await store.get(CLIP), before);
    assert.deepEqual(actions(page.shown.at(-1)), ['open', 'undo']);
    assert.equal(page.shown.at(-1).notice, undefined);
  });

  test('a lost answer leaves Undo, and pressing it again is undone (D39)', async () => {
    let presses = 0;
    const { store, page, deps } = await saved((m, port) => {
      presses += 1;
      if (presses === 1) port.drop();
      else port.reply({ type: 'undone', clip_id: m.clip_id });
    });
    assert.deepEqual(await press(deps, 'undo'), { outcome: 'nothing', code: 'port_lost' });
    assert.notEqual(await store.get(CLIP), undefined);
    assert.deepEqual(actions(page.shown.at(-1)), ['open', 'undo']);
    assert.equal(page.shown.at(-1).notice, 'Koru did not answer. Try again.');
    assert.deepEqual(await press(deps, 'undo'), { outcome: 'undone' });
    assert.equal(await store.get(CLIP), undefined);
  });

  test('no answer by the deadline: nothing was done', async () => {
    const { store, page, clock, deps } = await saved(() => {});
    const pressed = press(deps, 'undo');
    await new Promise((resolve) => setImmediate(resolve));
    clock.advance(ACTION_DEADLINE_MS);
    assert.deepEqual(await pressed, { outcome: 'nothing', code: 'timeout' });
    assert.notEqual(await store.get(CLIP), undefined);
    assert.equal(page.shown.at(-1).notice, 'Koru did not answer. Try again.');
  });

  test('an answer an action never gets (saved, ready) does nothing', async () => {
    for (const answer of [
      { type: 'saved', clip_id: CLIP, workspace: WORKSPACE, replayed: true },
      {
        type: 'ready',
        protocol: 1,
        koru_version: '0.0.0-dev',
        state: 'ready',
        koru_store: STORE_ID,
        workspace: WORKSPACE,
        settled_for_ms: 1,
        rechecked: [],
      },
      { type: 'opened', clip_id: CLIP },
    ]) {
      const { store, deps } = await saved((m, port) => port.reply(answer));
      assert.deepEqual(await press(deps, 'undo'), { outcome: 'nothing', code: 'protocol' });
      assert.notEqual(await store.get(CLIP), undefined);
    }
  });

  test('a record that is not saved is not acted on, and no port opens', async () => {
    const { store, helper, deps } = await saved(() => {});
    await store.delete(CLIP);
    assert.deepEqual(await press(deps, 'undo'), { outcome: 'nothing', code: 'no_record' });
    assert.equal(actionMessages(helper).length, 0);
  });
});
