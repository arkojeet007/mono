// SPDX-License-Identifier: MPL-2.0

// One whole save (S1) with a fake helper, a fake page and the in-memory store:
// the record's states in order, each written before the person is told, and
// the first answer of each failure.

import assert from 'node:assert/strict';
import { describe, test } from 'node:test';

import { Reassembly } from '../src/chunks.mjs';
import { LIMITS, messageBytes } from '../src/framing.mjs';
import { buildHello, validateFromExtension } from '../src/messages.mjs';
import { SAVE_DEADLINE_MS, destinationFromReady, saveTab } from '../src/save.mjs';
import { MemoryStore } from '../src/store.mjs';
import { makeWords } from '../src/words.mjs';
import { articleReading, englishGetMessage, fakeClock, fakeHelper, fakePage } from './helpers.mjs';

const CLIP = '0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d';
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

/** The helper of an ordinary save: ready, then saved with every picture missing (D29). */
function ordinaryHelper(m, port) {
  if (m.type === 'hello') port.reply(READY);
  if (m.type === 'commit') {
    const total = ordinaryHelper.pictures ?? 0;
    port.reply({
      type: 'saved',
      clip_id: m.clip_id,
      workspace: WORKSPACE,
      pictures_kept: 0,
      pictures_total: total,
      missing: total > 0 ? [{ reason: 'pictures', count: total }] : [],
      replayed: false,
    });
  }
}

function setup({ reading = articleReading(), script = ordinaryHelper, scriptable = true } = {}) {
  const store = new MemoryStore();
  const helper = fakeHelper(script, store);
  const page = fakePage(reading, { scriptable, store });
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
  return { store, helper, page, clock, deps };
}

const states = (store) =>
  store.writes.map((w) => (w.deleted ? 'deleted' : w.state + (w.commit_sent ? '+commit_sent' : '')));

describe('S1: the first clip', () => {
  test('reading → captured → sending → commit_sent → saved, each written before it is told', async () => {
    const { store, helper, page, deps } = setup();
    const record = await saveTab(deps, TAB);

    assert.deepEqual(states(store), [
      'reading',
      'reading', // the destination, once Koru answered
      'captured',
      'sending',
      'sending+commit_sent',
      'finished',
      'finished', // shown
    ]);
    // `reading` is on disk before Saving… is shown.
    assert.equal(page.shown[0].title, 'Saving…');
    assert.ok(page.writesWhenShown[0] >= 1);
    assert.equal(store.writes[0].clip_id, CLIP);
    assert.equal(store.writes[0].url, TAB.url);
    assert.equal(store.writes[0].clicked_at, 1_798_675_200_000);
    // The destination is the workspace and its Store.
    assert.deepEqual(store.writes[1].destination, {
      workspace_id: WORKSPACE.id,
      workspace_name: WORKSPACE.name,
      koru_store: STORE_ID,
    });
    // `captured` holds the Markdown, the picture list and the summary (D38).
    assert.ok(store.writes[2].markdown.startsWith('# A headline'));
    assert.deepEqual(store.writes[2].summary, {
      kind: 'article',
      pictures_total: 0,
      pictures_missing: 0,
      text_cut: false,
    });

    // What went to the helper, in order.
    const types = helper.sent.map((s) => s.message.type);
    assert.deepEqual(types, ['hello', 'begin', 'chunk', 'chunk', 'commit']);
    for (const s of helper.sent) {
      assert.ok(validateFromExtension(s.message).ok, s.message.type);
      assert.ok(messageBytes(s.message) <= LIMITS.maxMessageBytes);
    }
    assert.deepEqual(
      helper.sent[0].message,
      buildHello({ extensionVersion: '0.1.0', browser: 'chrome', purpose: 'save', clipId: CLIP }),
    );
    // Nothing is sent before `captured` is on disk; `commit` only after `commit_sent` is.
    const begin = helper.sent[1];
    assert.equal(store.writes[begin.writes - 1].state, 'sending');
    assert.ok(store.writes.slice(0, begin.writes).some((w) => w.state === 'captured'));
    const commit = helper.sent.at(-1);
    assert.equal(store.writes[commit.writes - 1].commit_sent, true);
    assert.deepEqual(commit.message, { type: 'commit', clip_id: CLIP, sent: [], left_out: [], closed_early: false });

    // The parts reassemble into what was captured.
    const reassembly = new Reassembly();
    for (const s of helper.sent.slice(1, -1)) assert.ok(reassembly.accept(s.message).ok);
    assert.equal(reassembly.markdown, store.writes[2].markdown);
    assert.deepEqual(reassembly.pictures, []);

    // The finished record has no page, and keeps its summary and the result.
    assert.equal(record.state, 'finished');
    assert.equal(record.outcome, 'saved');
    assert.equal(record.markdown, undefined);
    assert.equal(record.picture_list, undefined);
    assert.deepEqual(record.summary, store.writes[2].summary);
    assert.deepEqual(record.result.workspace, WORKSPACE);
    const onDisk = await store.get(CLIP);
    assert.equal(onDisk.markdown, undefined);
    assert.ok(onDisk.shown_at);

    // The outcome was written before it was shown.
    const last = page.shown.at(-1);
    assert.equal(last.title, 'Saved to Web clips');
    assert.equal(last.detail, 'in Reading · 400 words');
    assert.equal(last.tone, 'saved');
    assert.ok(store.writes[page.writesWhenShown.at(-1) - 1].state === 'finished');
    assert.equal(helper.port().open(), false, 'the port closes when the result is in');
  });

  test('a page with pictures reads Saved with parts missing in slice 1 (D29)', async () => {
    ordinaryHelper.pictures = 3;
    try {
      const { helper, page, deps } = setup({ reading: articleReading({ words: 2400, pictures: 3 }) });
      const record = await saveTab(deps, TAB);
      assert.equal(record.outcome, 'saved_missing');
      assert.deepEqual(record.summary, {
        kind: 'article',
        pictures_total: 3,
        pictures_missing: 3,
        text_cut: false,
      });
      const list = new Reassembly();
      for (const s of helper.sent.slice(1, -1)) list.accept(s.message);
      assert.deepEqual(list.pictures.map((p) => p.index), [0, 1, 2]);
      assert.equal(helper.sent[1].message.picture_count, 3);
      const view = page.shown.at(-1);
      assert.equal(view.title, 'Saved with parts missing');
      assert.deepEqual(view.reasons, ['3 of 3 pictures could not be kept.']);
      assert.equal(view.detail, 'in Reading · 2,400 words');
    } finally {
      ordinaryHelper.pictures = 0;
    }
  });

  test('a page with no article is saved as a link', async () => {
    const reading = { url: TAB.url, title: 'Example', lang: '', dir: '', still_loading: false, article: null };
    const { helper, page, deps } = setup({ reading });
    const record = await saveTab(deps, TAB);
    assert.equal(record.outcome, 'saved_link');
    const begin = helper.sent[1].message;
    assert.equal(begin.kind, 'link');
    assert.equal(begin.picture_count, 0);
    assert.equal(begin.site_name, undefined);
    assert.equal(page.shown.at(-1).title, 'Saved the link only');
    assert.equal(page.shown.at(-1).detail, 'Koru found no article on this page.');
  });
});

describe('the destination (D14, TECHNICAL §6)', () => {
  const ready = (settled) => ({ ...READY, settled_for_ms: settled });
  const timing = (over) => ({ clickedAt: 1_000_000, clickSteady: 500, now: 1_002_000, steadyNow: 2_500, ...over });

  test('settled for longer than the time since the click: that workspace', () => {
    assert.deepEqual(destinationFromReady(ready(2_001), timing()), {
      workspaceId: WORKSPACE.id,
      workspaceName: WORKSPACE.name,
      koruStore: STORE_ID,
    });
  });

  test('settled for exactly the time since the click, or less: none', () => {
    assert.equal(destinationFromReady(ready(2_000), timing()), null);
    assert.equal(destinationFromReady(ready(0), timing()), null);
  });

  test('no `settled_for_ms` (a `ready` to a hello that named its workspace, vector H15): none', () => {
    const { settled_for_ms: _, ...named } = READY;
    assert.equal(destinationFromReady(named, timing()), null);
  });

  test('the larger of the two measures counts', () => {
    // The clock was moved forward: the wall measure is larger, and asks.
    assert.equal(destinationFromReady(ready(5_000), timing({ now: 1_006_000 })), null);
    // The clock was moved back: the steady measure still holds.
    assert.equal(destinationFromReady(ready(1_500), timing({ now: 999_000 })), null);
    assert.ok(destinationFromReady(ready(2_001), timing({ now: 999_000 })));
  });

  test('without the steady measure (the background restarted): none', () => {
    assert.equal(destinationFromReady(ready(1e9), timing({ clickSteady: undefined })), null);
  });

  test('Koru switched since the click: nothing is sent, the page waits with the proposed workspace', async () => {
    const script = (m, port) => {
      if (m.type === 'hello') port.reply(ready(0));
    };
    const { store, helper, page, deps } = setup({ script });
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'waiting');
    assert.equal(record.reason, 'destination');
    assert.equal(record.destination, null, 'no destination');
    assert.deepEqual(record.proposed, {
      workspace_id: WORKSPACE.id,
      workspace_name: WORKSPACE.name,
      koru_store: STORE_ID,
    });
    assert.ok(record.markdown, 'the page is kept');
    assert.deepEqual(helper.sent.map((s) => s.message.type), ['hello'], 'nothing is sent');
    assert.deepEqual(states(store).slice(0, 3), ['reading', 'captured', 'waiting']);
    assert.equal(page.hidden, 1, 'Saving… is taken off the page; the panel asks');
    assert.deepEqual(page.shown.map((v) => v.title), ['Saving…']);
  });
});

describe('the first answer of each failure', () => {
  test('Koru has no Profile yet: the page is kept and waits', async () => {
    const script = (m, port) => {
      if (m.type === 'hello') {
        port.reply({ type: 'ready', protocol: 1, koru_version: '0.0.0-dev', state: 'needs_setup', koru_store: STORE_ID, rechecked: [] });
      }
    };
    const { store, helper, page, deps } = setup({ script });
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'waiting');
    assert.equal(record.reason, 'needs_setup');
    assert.ok(record.markdown, 'the page is kept');
    assert.equal(record.destination, null);
    assert.deepEqual(helper.sent.map((s) => s.message.type), ['hello']);
    assert.deepEqual(states(store).slice(0, 3), ['reading', 'captured', 'waiting']);
    assert.equal(page.shown.at(-1).title, 'Koru is not set up yet');
    assert.equal(page.shown.at(-1).detail, 'This page is kept on this computer. Open Koru to finish setting it up.');
  });

  test('Koru is not on this computer: nothing is kept', async () => {
    const script = (m, port) => port.drop('Specified native messaging host not found.');
    const { page, deps } = setup({ script });
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'finished');
    assert.equal(record.outcome, 'not_saved_nothing_kept');
    assert.equal(record.reason, 'not_on_computer');
    assert.equal(record.markdown, undefined);
    assert.equal(page.shown.at(-1).title, 'Koru is not on this computer');
    assert.equal(page.shown.at(-1).detail, 'This page was not saved.');
  });

  test('Koru unavailable at hello: not saved, the page kept', async () => {
    const script = (m, port) => port.reply({ type: 'error', code: 'koru_unavailable' });
    const { page, deps } = setup({ script });
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'failed_kept');
    assert.equal(record.code, 'koru_unavailable');
    assert.ok(record.markdown);
    assert.equal(page.shown.at(-1).title, 'Not saved');
    assert.equal(page.shown.at(-1).detail, null);
  });

  test('the port is lost after commit: unconfirmed, never Not saved (D18)', async () => {
    const script = (m, port) => {
      if (m.type === 'hello') port.reply(READY);
      if (m.type === 'commit') port.drop();
    };
    const { page, deps } = setup({ script });
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'unconfirmed');
    assert.equal(record.commit_sent, true);
    assert.ok(record.markdown, 'everything stays');
    assert.equal(page.shown.at(-1).title, 'Koru has not confirmed this save.');
  });

  test('error unconfirmed after commit is unconfirmed too', async () => {
    const script = (m, port) => {
      if (m.type === 'hello') port.reply(READY);
      if (m.type === 'commit') port.reply({ type: 'error', clip_id: CLIP, code: 'unconfirmed' });
    };
    const { deps } = setup({ script });
    assert.equal((await saveTab(deps, TAB)).state, 'unconfirmed');
  });

  test('the disk is full: not saved, kept, and the sentence says so', async () => {
    const script = (m, port) => {
      if (m.type === 'hello') port.reply(READY);
      if (m.type === 'commit') port.reply({ type: 'error', clip_id: CLIP, code: 'write_failed', cause: 'disk_full' });
    };
    const { page, deps } = setup({ script });
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'failed_kept');
    assert.equal(record.cause, 'disk_full');
    assert.equal(page.shown.at(-1).title, 'Not saved');
    assert.equal(page.shown.at(-1).detail, "This computer's disk is full. The page is kept in this browser.");
  });

  test('a page that cannot be scripted: nothing is recorded', async () => {
    const { store, page, deps, helper } = setup({ scriptable: false });
    const result = await saveTab(deps, TAB);
    assert.equal(result.state, 'not_scriptable');
    assert.deepEqual(await store.list(), []);
    assert.equal(page.shown.length, 0);
    assert.equal(helper.port().open(), false);
  });

  test('the page cannot be read: not saved, nothing kept', async () => {
    const { deps } = setup({ reading: new Error('No tab with id: 7') });
    const record = await saveTab(deps, TAB);
    assert.equal(record.outcome, 'not_saved_nothing_kept');
    assert.equal(record.reason, 'not_read');
  });

  test('no answer from Koru in 90 seconds: Saving… ends, not saved, kept (R11)', async () => {
    const { deps, clock, page } = setup({ script: () => {} });
    const saving = saveTab(deps, TAB);
    for (let i = 0; i < 5; i += 1) await new Promise(setImmediate);
    clock.advance(SAVE_DEADLINE_MS);
    const record = await saving;
    assert.equal(record.state, 'failed_kept');
    assert.equal(record.code, 'timeout');
    assert.equal(page.shown.at(-1).title, 'Not saved');
    assert.equal(clock.pending(), 0);
  });

  test('a message the contract does not allow ends the port', async () => {
    const script = (m, port) => {
      if (m.type === 'hello') port.reply(READY);
      if (m.type === 'commit') port.reply({ type: 'error', clip_id: CLIP, code: 'busy' });
    };
    const { deps } = setup({ script });
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'unconfirmed');
    assert.equal(record.code, 'protocol');
  });
});

describe('limits (S5, TECHNICAL §6)', () => {
  /** The helper's answer to a cut text: saved, the text named missing (contract §6). */
  function cutTextHelper(m, port) {
    if (m.type === 'hello') port.reply(READY);
    if (m.type === 'begin') cutTextHelper.begin = m;
    if (m.type === 'commit') {
      port.reply({
        type: 'saved',
        clip_id: m.clip_id,
        workspace: WORKSPACE,
        pictures_kept: 0,
        pictures_total: cutTextHelper.begin.picture_count,
        missing: [
          ...(cutTextHelper.begin.text_cut ? [{ reason: 'text' }] : []),
          ...(cutTextHelper.begin.picture_count > 0
            ? [{ reason: 'pictures', count: cutTextHelper.begin.picture_count }]
            : []),
        ],
        replayed: false,
      });
    }
  }

  test('a page over 8 MiB is cut, sent within the limit, and reads as the design\'s state 4', async () => {
    const reading = articleReading({ words: 60, pictures: 2 });
    const block = `${'€'.repeat(1024 * 1024)}`;
    reading.article.markdown = `![a](koru-clip:0)\n\n${block}\n\n${block}\n\n${block}\n\n![b](koru-clip:1)\n`;
    const { helper, page, deps } = setup({ reading, script: cutTextHelper });
    const record = await saveTab(deps, TAB);

    const begin = helper.sent[1].message;
    assert.equal(begin.text_cut, true);
    assert.equal(begin.picture_count, 1, 'the picture in the cut part left the count');
    const received = new Reassembly();
    for (const s of helper.sent.slice(1, -1)) assert.ok(received.accept(s.message).ok);
    assert.ok(new TextEncoder().encode(received.markdown).length <= LIMITS.maxMarkdownBytes);
    assert.equal(received.markdown, `![a](koru-clip:0)\n\n${block}\n\n${block}\n`);
    assert.deepEqual(received.pictures.map((p) => p.index), [0]);

    assert.equal(record.outcome, 'saved_missing');
    assert.equal(record.summary.text_cut, true);
    const view = page.shown.at(-1);
    assert.equal(view.title, 'Saved with parts missing');
    assert.deepEqual(view.reasons, [
      'The page was too long, and the end of its text could not be kept.',
      '1 of 1 picture could not be kept.',
    ]);
    // State 4: the words are not the page's, so the line leaves them out.
    assert.equal(view.detail, 'in Reading');
  });

  test('a stored record over the limits is never sent: too_large before begin leaves', async () => {
    const { helper, store, deps } = setup();
    const put = store.put.bind(store);
    // A record written over the limit (an older build, say) is caught as it leaves.
    store.put = async (record) => {
      if (record.state === 'sending') record.markdown = 'x'.repeat(LIMITS.maxMarkdownBytes + 1);
      return put(record);
    };
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'failed_kept');
    assert.equal(record.code, 'too_large');
    assert.ok(!helper.sent.some((s) => s.message.type === 'begin'));
  });
});
