// SPDX-License-Identifier: MPL-2.0

// Cancel on the confirmation (PLAN Increment 9, S6; D16, D25; TECHNICAL §7
// "Cancel, by state", §8 "Cancel"), in each state a save passes through,
// with a fake helper, a fake page and the in-memory store. The line is
// Koru having the clip: before it, the record and the page go and the
// confirmation closes; after it, the person sees the clip saved, with Undo,
// and is never told it was cancelled.

import assert from 'node:assert/strict';
import { describe, test } from 'node:test';

import { cancelSave, saveTab } from '../src/save.mjs';
import { MemoryStore } from '../src/store.mjs';
import { makeWords } from '../src/words.mjs';
import { articleReading, englishGetMessage, fakeClock, fakeHelper, fakePage } from './helpers.mjs';

const CLIP = '0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d';
const SECOND = '1e1e1e1e-1e1e-4e1e-8e1e-1e1e1e1e1e1e';
const WORKSPACE = { id: '44444444-4444-4444-8444-444444444444', name: 'Reading' };
const STORE_ID = 'store-6f6f6f6f6f6f6f6f';
const TAB = { id: 7, url: 'https://example.org/a/b', title: 'A headline - Example' };

const READY = {
  type: 'ready',
  protocol: 1,
  koru_version: '0.0.0-dev',
  state: 'ready',
  koru_store: STORE_ID,
  workspace: WORKSPACE,
  settled_for_ms: 42000,
  rechecked: [],
};

const SAVED = (clipId) => ({
  type: 'saved',
  clip_id: clipId,
  workspace: WORKSPACE,
  pictures_kept: 0,
  pictures_total: 0,
  missing: [],
  replayed: false,
});

/**
 * A save whose helper runs `script`, with `on(event, …)` hooks the script
 * uses to press Cancel at a given moment. `capture` replaces the page's
 * reading, to hold it open.
 */
function setup({ script, capture, ids = [CLIP] } = {}) {
  const store = new MemoryStore();
  const logged = [];
  const deps = {
    store,
    clock: fakeClock(),
    uuid: () => ids.shift(),
    words: makeWords(englishGetMessage(), { locale: 'en', dir: 'ltr' }),
    identity: { extensionVersion: '0.1.0', browser: 'chrome' },
    locale: 'en',
    log: (event, fields) => logged.push({ event, ...fields }),
  };
  const helper = fakeHelper((m, port) => script(m, port, deps), store);
  const page = fakePage(articleReading(), { store });
  if (capture) page.capture = capture;
  deps.connect = helper.connect;
  deps.page = page;
  return { store, helper, page, deps, logged };
}

const press = (deps, clipId = CLIP) => cancelSave(deps, { clipId, tabId: TAB.id });

const states = (store) =>
  store.writes.map((w) => (w.deleted ? 'deleted' : w.state + (w.commit_sent ? '+commit_sent' : '')));

const types = (helper) => helper.sent.map((s) => s.message.type);

/** Wait until `check()` holds, a turn of the event loop at a time. */
async function until(check) {
  for (let i = 0; i < 100 && !check(); i += 1) await new Promise((r) => setImmediate(r));
  assert.ok(check(), 'never happened');
}

describe('the confirmation offers Cancel while it says Saving… (D25)', () => {
  test('the saving view carries the clip and one Cancel button', async () => {
    const { page, deps } = setup({
      script: (m, port) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') port.reply(SAVED(m.clip_id));
      },
    });
    await saveTab(deps, TAB);
    assert.equal(page.shown[0].title, 'Saving…');
    assert.equal(page.shown[0].clip_id, CLIP);
    assert.deepEqual(page.shown[0].actions, [{ action: 'cancel', label: 'Cancel' }]);
    assert.equal(page.shown[0].settled, false);
    // The saved view that follows has Open in Koru and Undo, no Cancel.
    assert.deepEqual(
      page.shown.at(-1).actions.map((a) => a.action),
      ['open', 'undo'],
    );
  });
});

describe('Cancel before anything is sent: the record and the page go', () => {
  test('in `reading`, before Koru answers: the port closes, and nothing else is sent', async () => {
    const { store, helper, page, deps } = setup({ script: () => {} });
    const saving = saveTab(deps, TAB);
    await until(() => page.shown.length === 1);
    assert.deepEqual(await press(deps), { outcome: 'asked' });
    assert.deepEqual(await saving, { clip_id: CLIP, state: 'cancelled' });
    assert.equal(await store.get(CLIP), undefined);
    assert.equal(states(store).at(-1), 'deleted');
    assert.deepEqual(types(helper), ['hello']);
    assert.equal(helper.port().open(), false);
    // Deleted before the confirmation closes; it is never told anything else.
    assert.equal(page.hidden, 1);
    assert.equal(page.shown.length, 1);
  });

  test('in `reading`, while the page is still being read: nothing is captured or sent', async () => {
    let finishReading;
    const { store, helper, page, deps } = setup({
      script: (m, port) => {
        if (m.type === 'hello') port.reply(READY);
      },
      capture: () =>
        new Promise((resolve) => {
          finishReading = () => resolve(articleReading());
        }),
    });
    const saving = saveTab(deps, TAB);
    await until(() => finishReading !== undefined && store.writes.length >= 2);
    await press(deps);
    finishReading();
    assert.deepEqual(await saving, { clip_id: CLIP, state: 'cancelled' });
    assert.deepEqual(states(store), ['reading', 'reading', 'deleted']);
    assert.deepEqual(types(helper), ['hello']);
    assert.equal(page.hidden, 1);
  });

  test('`captured`, `waiting` and `failed_kept` with no save running: the record goes', async () => {
    for (const state of ['reading', 'captured', 'waiting', 'failed_kept']) {
      const { store, page, deps, helper } = setup({ script: () => {} });
      await store.put({ clip_id: CLIP, state, markdown: '# kept', destination: null });
      assert.deepEqual(await press(deps), { outcome: 'cancelled' }, state);
      assert.equal(await store.get(CLIP), undefined, state);
      assert.equal(page.hidden, 1, state);
      assert.equal(helper.sent.length, 0, `${state}: no port`);
    }
  });
});

describe('Cancel while sending: `cancelling`, then what Koru answers', () => {
  test('before `commit`: commit is never sent, the helper answers `cancelled`, and the record goes', async () => {
    const { store, helper, page, deps } = setup({
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'begin') press(d);
        if (m.type === 'cancel') port.reply({ type: 'cancelled', clip_id: m.clip_id });
      },
    });
    assert.deepEqual(await saveTab(deps, TAB), { clip_id: CLIP, state: 'cancelled' });
    assert.deepEqual(types(helper), ['hello', 'begin', 'chunk', 'chunk', 'cancel']);
    assert.deepEqual(states(store).slice(-3), ['sending', 'cancelling', 'deleted']);
    assert.equal(await store.get(CLIP), undefined);
    assert.equal(page.hidden, 1);
  });

  test('before `commit`, and the port is lost: nothing could be published, and the record goes', async () => {
    const { store, page, deps } = setup({
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'begin') press(d);
        if (m.type === 'cancel') port.drop();
      },
    });
    assert.deepEqual(await saveTab(deps, TAB), { clip_id: CLIP, state: 'cancelled' });
    assert.equal(await store.get(CLIP), undefined);
    assert.equal(page.hidden, 1);
  });

  test('after `commit`, answered `cancelled` (before the send): the record goes, page and all', async () => {
    const { store, helper, page, deps } = setup({
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') press(d);
        if (m.type === 'cancel') port.reply({ type: 'cancelled', clip_id: m.clip_id });
      },
    });
    assert.deepEqual(await saveTab(deps, TAB), { clip_id: CLIP, state: 'cancelled' });
    assert.deepEqual(types(helper).slice(-2), ['commit', 'cancel']);
    // `cancelling` keeps everything until the answer (TECHNICAL §7).
    const cancelling = store.writes.find((w) => w.state === 'cancelling');
    assert.equal(cancelling.commit_sent, true);
    assert.ok(cancelling.markdown.startsWith('# A headline'));
    assert.equal(states(store).at(-1), 'deleted');
    assert.equal(page.hidden, 1);
  });

  test('after `commit`, answered `saved` (after the send): Saved with Undo, never cancelled (D16)', async () => {
    const { store, page, deps } = setup({
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') press(d);
        if (m.type === 'cancel') port.reply(SAVED(m.clip_id));
      },
    });
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'finished');
    assert.equal(record.outcome, 'saved');
    assert.equal(record.markdown, undefined, 'the page is dropped');
    assert.deepEqual(states(store).slice(-3), ['cancelling+commit_sent', 'finished', 'finished']);
    assert.equal(page.hidden, 0);
    assert.equal(page.shown.at(-1).title, 'Saved to Web clips');
    assert.deepEqual(
      page.shown.at(-1).actions.map((a) => a.action),
      ['open', 'undo'],
    );
  });

  test('`saved` already on its way when Cancel is pressed: the same, Saved with Undo', async () => {
    const { store, helper, page, deps } = setup({
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') {
          port.reply(SAVED(m.clip_id));
          press(d);
        }
      },
    });
    const record = await saveTab(deps, TAB);
    assert.equal(record.outcome, 'saved');
    assert.equal((await store.get(CLIP)).outcome, 'saved');
    assert.equal(types(helper).at(-1), 'cancel', 'the press reached the helper');
    assert.equal(page.hidden, 0);
    assert.equal(page.shown.at(-1).title, 'Saved to Web clips');
  });

  test('after `commit`, a settled `error`: nothing is in Koru, and the record goes', async () => {
    const { store, page, deps } = setup({
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') press(d);
        if (m.type === 'cancel') {
          port.reply({ type: 'error', clip_id: m.clip_id, code: 'write_failed', cause: 'disk_full' });
        }
      },
    });
    assert.deepEqual(await saveTab(deps, TAB), { clip_id: CLIP, state: 'cancelled' });
    assert.equal(await store.get(CLIP), undefined);
    assert.equal(page.hidden, 1);
  });

  for (const [name, answer] of [
    ['the port is lost', (port) => port.drop()],
    ['the helper answers `unconfirmed`', (port, m) =>
      port.reply({ type: 'error', clip_id: m.clip_id, code: 'unconfirmed' })],
  ]) {
    test(`after \`commit\`, ${name}: Koru may have it, so the record stays \`cancelling\`, page kept`, async () => {
      const { store, page, deps, logged } = setup({
        script: (m, port, d) => {
          if (m.type === 'hello') port.reply(READY);
          if (m.type === 'commit') press(d);
          if (m.type === 'cancel') answer(port, m);
        },
      });
      const record = await saveTab(deps, TAB);
      assert.equal(record.state, 'cancelling');
      const onDisk = await store.get(CLIP);
      assert.equal(onDisk.state, 'cancelling');
      assert.equal(onDisk.commit_sent, true);
      assert.ok(onDisk.markdown.startsWith('# A headline'), 'nothing kept is lost');
      // Never closed, which would say cancelled. The confirmation says
      // Cancelling…, with no buttons, and fades (the user's answer to
      // Increment 9's question); written before it is shown.
      assert.equal(page.hidden, 0);
      assert.equal(page.shown.length, 2);
      assert.deepEqual(page.shown[1], {
        tone: 'progress',
        title: 'Cancelling…',
        reasons: [],
        detail: null,
        settled: true,
        lang: 'en',
        dir: 'ltr',
      });
      assert.equal(store.writes[page.writesWhenShown[1] - 1].state, 'cancelling');
      assert.ok(logged.some((l) => l.event === 'cancel_unanswered'));
    });
  }

  test('after `commit`, no answer in 90 seconds: the record stays `cancelling`, and the confirmation says so', async () => {
    const { store, page, deps } = setup({
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') press(d);
      },
    });
    const saving = saveTab(deps, TAB);
    await until(() => store.writes.some((w) => w.state === 'cancelling'));
    deps.clock.advance(90_000);
    assert.equal((await saving).state, 'cancelling');
    assert.equal(page.shown.at(-1).title, 'Cancelling…');
    assert.equal(page.shown.at(-1).settled, true);
    assert.equal(page.shown.at(-1).actions, undefined);
  });
});

describe('a second Cancel, and Cancel once the answer has come', () => {
  test('a second press while the first is answered sends one `cancel`', async () => {
    const outcomes = [];
    const { helper, deps } = setup({
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') {
          press(d).then((o) => outcomes.push(o.outcome));
          press(d).then((o) => outcomes.push(o.outcome));
        }
        if (m.type === 'cancel') port.reply({ type: 'cancelled', clip_id: m.clip_id });
      },
    });
    assert.equal((await saveTab(deps, TAB)).state, 'cancelled');
    assert.deepEqual(outcomes.sort(), ['already', 'asked']);
    assert.equal(types(helper).filter((t) => t === 'cancel').length, 1);
    // And once it is over: nothing is left to cancel.
    assert.deepEqual(await press(deps), { outcome: 'none' });
    assert.equal(types(helper).filter((t) => t === 'cancel').length, 1);
  });

  test('Cancel after `saved` arrived: the saved view comes back, the record is untouched, nothing is sent', async () => {
    const { store, helper, page, deps } = setup({
      script: (m, port) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') port.reply(SAVED(m.clip_id));
      },
    });
    await saveTab(deps, TAB);
    const before = await store.get(CLIP);
    const sent = helper.sent.length;
    assert.deepEqual(await press(deps), { outcome: 'finished' });
    assert.deepEqual(await store.get(CLIP), before);
    assert.equal(helper.sent.length, sent);
    assert.equal(page.hidden, 0);
    assert.equal(page.shown.at(-1).title, 'Saved to Web clips');
  });
});

describe('Cancel when the port is already gone', () => {
  test('the save failed before `commit` (page kept): the record goes', async () => {
    const { store, page, deps } = setup({
      script: (m, port) => {
        if (m.type === 'hello') port.reply({ type: 'error', clip_id: m.clip_id, code: 'koru_unavailable' });
      },
    });
    assert.equal((await saveTab(deps, TAB)).state, 'failed_kept');
    assert.deepEqual(await press(deps), { outcome: 'cancelled' });
    assert.equal(await store.get(CLIP), undefined);
    assert.equal(page.hidden, 1);
  });

  test('the save is unconfirmed: Koru may have it; nothing changes here until Increment 10 asks again', async () => {
    const { store, page, deps, logged } = setup({
      script: (m, port) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit') port.drop();
      },
    });
    assert.equal((await saveTab(deps, TAB)).state, 'unconfirmed');
    const before = await store.get(CLIP);
    assert.deepEqual(await press(deps), { outcome: 'later' });
    assert.deepEqual(await store.get(CLIP), before);
    assert.equal(page.hidden, 0);
    assert.ok(logged.some((l) => l.event === 'cancel_later'));
  });

  test('a record left `sending` before `commit` by a restart: nothing could be published, it goes', async () => {
    const { store, deps } = setup({ script: () => {} });
    await store.put({ clip_id: CLIP, state: 'sending', commit_sent: false, markdown: '# x' });
    assert.deepEqual(await press(deps), { outcome: 'cancelled' });
    assert.equal(await store.get(CLIP), undefined);
  });

  test('a record left `sending` after `commit`: Koru may have it, and it stays', async () => {
    const { store, deps } = setup({ script: () => {} });
    await store.put({ clip_id: CLIP, state: 'sending', commit_sent: true, markdown: '# x' });
    assert.deepEqual(await press(deps), { outcome: 'later' });
    assert.equal((await store.get(CLIP)).state, 'sending');
  });
});

describe('after a cancelled save', () => {
  test('saving the same page again is a new clip, not a retry of the cancelled one', async () => {
    const { store, helper, deps } = setup({
      ids: [CLIP, SECOND],
      script: (m, port, d) => {
        if (m.type === 'hello') port.reply(READY);
        if (m.type === 'commit' && m.clip_id === CLIP) press(d, CLIP);
        if (m.type === 'cancel') port.reply({ type: 'cancelled', clip_id: m.clip_id });
        if (m.type === 'commit' && m.clip_id === SECOND) port.reply(SAVED(m.clip_id));
      },
    });
    assert.equal((await saveTab(deps, TAB)).state, 'cancelled');
    const record = await saveTab(deps, TAB);
    assert.equal(record.clip_id, SECOND);
    assert.equal(record.outcome, 'saved');
    assert.equal(record.result.replayed, false);
    // The second hello names no destination and rechecks nothing: it is a
    // first try, and nothing of the cancelled save is left to make it one.
    const hellos = helper.sent.filter((s) => s.message.type === 'hello').map((s) => s.message);
    assert.equal(hellos[1].clip_id, SECOND);
    assert.equal(hellos[1].workspace_id, undefined);
    assert.deepEqual(hellos[1].recheck, []);
    assert.equal(await store.get(CLIP), undefined);
  });
});
