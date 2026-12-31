// SPDX-License-Identifier: MPL-2.0

// Saves Koru may have (PLAN Increment 10; TECHNICAL §6, §7, §8 "Koru does
// not answer", "Cancel"; §20 third and fourth rounds; D18, D19, D35, D38).
// First every state of the record against every event, with the rules
// asserted after each step; then the cases the plan names, one by one.

import assert from 'node:assert/strict';
import { describe, test } from 'node:test';

import { limitStored, processCapture } from '../src/capture.mjs';
import { needsYouCount, PanelSession } from '../src/panel.mjs';
import {
  newRecord,
  toCancelling,
  toCaptured,
  toFailedKept,
  toSaved,
  toSending,
  toUnconfirmed,
  toWaiting,
  toWithdrawn,
  withCommitSent,
  withDestination,
  withUnseen,
} from '../src/record.mjs';
import { saveTab } from '../src/save.mjs';
import { MemoryStore } from '../src/store.mjs';
import {
  ALARM_PREFIX,
  cancelFor,
  onAlarm,
  recover,
  retryFrom,
  saveAndSettle,
  settle,
  tryEachUnsettled,
} from '../src/unsettled.mjs';
import { makeWords } from '../src/words.mjs';
import { articleReading, englishGetMessage, fakeClock, fakePage } from './helpers.mjs';

const CLIP = '0a0a0a0a-0a0a-4a0a-8a0a-0a0a0a0a0a0a';
const OTHER = '1b1b1b1b-1b1b-4b1b-8b1b-1b1b1b1b1b1b';
const WORKSPACE = { id: '44444444-4444-4444-8444-444444444444', name: 'Reading' };
const STORE_ID = 'store-6f6f6f6f6f6f6f6f';
const TAB = { id: 7, url: 'https://example.org/a/b', title: 'A headline - Example' };
const PAGE_FIELDS = ['markdown', 'picture_list', 'left_out'];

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
/** The helper's `ready` to a try that named the workspace: no `settled_for_ms` (vector H15). */
const READY_NAMED = (({ settled_for_ms: _figure, ...rest }) => rest)(READY);
/** `ready` as the helper gives it: with the figure only when Koru chose the workspace. */
const READY_FOR = (m) => (m.workspace_id ? READY_NAMED : READY);
const SAVED = (clipId) => ({
  type: 'saved',
  clip_id: clipId,
  workspace: WORKSPACE,
  pictures_kept: 0,
  pictures_total: 0,
  missing: [],
  replayed: false,
});
const REPLAYED = (clipId) => ({ type: 'saved', clip_id: clipId, workspace: WORKSPACE, replayed: true });
const ERROR = (clipId, code, extra = {}) => ({ type: 'error', clip_id: clipId, code, ...extra });

/**
 * A helper scripted by what it answers to each message type of a port:
 * `hello`, `commit`, `cancel`. Each answer is a message, a function of the
 * message, 'drop' (the port is lost), or absent (no answer). `behave` can be
 * changed between ports. Every port's messages are kept apart, so "sent
 * once per attempt" is a count on one port.
 */
function scriptedHelper(store) {
  const ports = [];
  const helper = {
    behave: {},
    ports,
    connect() {
      const listeners = { message: [], disconnect: [] };
      let open = true;
      const sent = [];
      const replies = [];
      ports.push({ sent, replies, isOpen: () => open });
      const reply = (message) =>
        queueMicrotask(() => {
          if (!open) return;
          replies.push(message);
          for (const l of listeners.message) l(structuredClone(message));
        });
      const drop = () =>
        queueMicrotask(() => {
          if (!open) return;
          open = false;
          for (const l of listeners.disconnect) l('Native host has exited.');
        });
      return {
        postMessage(message) {
          if (!open) throw new Error('Attempting to use a disconnected port object');
          sent.push({ message: structuredClone(message), writes: store.writes.length });
          const answer = helper.behave[message.type];
          const value = typeof answer === 'function' ? answer(message) : answer;
          if (value === 'drop') drop();
          else if (value) reply(value);
        },
        onMessage: (l) => listeners.message.push(l),
        onDisconnect: (l) => listeners.disconnect.push(l),
        disconnect() {
          open = false;
        },
      };
    },
  };
  return helper;
}

function makeDeps({ store = new MemoryStore(), ids = [CLIP], clock = fakeClock() } = {}) {
  const helper = scriptedHelper(store);
  const logged = [];
  const alarms = { set: new Map(), cleared: [] };
  const deps = {
    store,
    clock,
    uuid: () => ids.shift(),
    words: makeWords(englishGetMessage(), { locale: 'en', dir: 'ltr' }),
    identity: { extensionVersion: '0.1.0', browser: 'chrome' },
    locale: 'en',
    log: (event, fields) => logged.push({ event, ...fields }),
    connect: () => helper.connect(),
    page: fakePage(articleReading(), { store }),
    alarms: {
      create: (name, when) => alarms.set.set(name, when),
      clear: (name) => {
        alarms.cleared.push(name);
        alarms.set.delete(name);
      },
    },
  };
  return { deps, store, helper, logged, alarms, clock };
}

/** Wait until `check()` holds, a turn of the event loop at a time. */
async function until(check) {
  for (let i = 0; i < 200 && !check(); i += 1) await new Promise((r) => setImmediate(r));
  assert.ok(check(), 'never happened');
}

const settleTurns = async () => {
  for (let i = 0; i < 20; i += 1) await new Promise((r) => setImmediate(r));
};

/**
 * Every try this test started ends, as each does in the browser by its own
 * 90-second timer: the fake clock is moved on until nothing is pending, so
 * no try is left running into the next test.
 */
async function drain(clock) {
  for (let i = 0; i < 40; i += 1) {
    await settleTurns();
    if (clock.pending() === 0) return;
    clock.advance(120_000);
  }
  assert.fail('tries still pending');
}

function captureOf(raw = articleReading({ words: 60 })) {
  return limitStored(processCapture(raw, { locale: 'en' })).capture;
}

/** A record in `state`, built by the record's own moves. */
function recordIn(state, { clipId = CLIP, capture = captureOf(), clickedAt = 1_798_675_100_000 } = {}) {
  let r = newRecord({ clipId, url: TAB.url, title: TAB.title, clickedAt });
  if (state === 'reading') return r;
  r = withDestination(r, { workspaceId: WORKSPACE.id, workspaceName: WORKSPACE.name, koruStore: STORE_ID });
  r = toCaptured(r, capture);
  if (state === 'captured') return r;
  if (state === 'waiting') return toWaiting(r, { reason: 'needs_setup' });
  r = toSending(r);
  if (state === 'sending') return r;
  if (state === 'failed_kept') return toFailedKept(r, { code: 'koru_unavailable' });
  r = withCommitSent(r);
  if (state === 'sending+commit_sent') return r;
  r = toUnconfirmed(r, { code: 'port_lost' });
  if (state === 'unconfirmed') return r;
  if (state === 'cancelling') return toCancelling(r);
  if (state === 'withdrawn') return toWithdrawn(r);
  if (state === 'finished') return withUnseen(toSaved(r, SAVED(clipId)));
  throw new Error(`no fixture for ${state}`);
}

const hasPage = (record) => record !== undefined && PAGE_FIELDS.some((f) => f in record);

/**
 * The rules, after any step (PLAN Increment 10, the coordinator's list):
 * - a page is discarded only when the person cancelled, or Koru holds the
 *   clip (it answered `saved`, `clip_gone` or a recheck `saved`/`gone`);
 * - a record never becomes `failed_kept` while an earlier attempt is unsettled;
 * - `withdrawn` keeps the summary and no page bytes;
 * - nothing is sent twice for one attempt: one `hello`, one `begin`, one
 *   `commit` and one `cancel` at most on any port.
 */
function assertRules({ before, after, cancelled, helper }) {
  const koruHeld = helper.ports.some((p) =>
    p.replies.some(
      (m) =>
        (m.type === 'saved' && m.clip_id === before.clip_id) ||
        (m.type === 'error' && m.code === 'clip_gone' && m.clip_id === before.clip_id),
    ),
  );
  // A `cancelling` record is one the person already cancelled.
  const personCancelled = cancelled || before.state === 'cancelling';
  if (hasPage(before) && !hasPage(after)) {
    assert.ok(personCancelled || koruHeld, `page of a ${before.state} record let go without Cancel or Koru holding it`);
  }
  if (['unconfirmed', 'cancelling', 'sending+commit_sent'].includes(stateOf(before))) {
    assert.notEqual(after?.state, 'failed_kept', 'failed_kept while an attempt is unsettled');
  }
  if (after?.state === 'withdrawn') {
    assert.ok(after.summary, 'withdrawn without its summary');
    assert.ok(!hasPage(after), 'withdrawn with page bytes');
  }
  for (const port of helper.ports) {
    for (const type of ['hello', 'begin', 'commit', 'cancel']) {
      const n = port.sent.filter((s) => s.message.type === type).length;
      assert.ok(n <= 1, `${type} sent ${n} times on one port`);
    }
    // `commit` and `cancel` never both on one port before an answer: a
    // cancel pressed before `commit` means `commit` is never sent.
    const types = port.sent.map((s) => s.message.type);
    if (types.includes('cancel') && types.includes('commit')) {
      assert.ok(types.indexOf('commit') < types.indexOf('cancel'));
    }
  }
}

const stateOf = (record) => (record?.state === 'sending' && record.commit_sent ? 'sending+commit_sent' : record?.state);

// --- Every state against every event --------------------------------------

const STATES = [
  'reading',
  'captured',
  'sending',
  'sending+commit_sent',
  'unconfirmed',
  'cancelling',
  'waiting',
  'failed_kept',
  'withdrawn',
  'finished',
];

/** What the helper does on the port the event opens. */
const ANSWERS = {
  'found (saved, replayed)': { hello: (m) => REPLAYED(m.clip_id) },
  'not found, then saved': { hello: READY_FOR, commit: (m) => SAVED(m.clip_id), cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) },
  'not found, then the port lost': { hello: READY_FOR, commit: 'drop', cancel: 'drop' },
  'not found, then refused (write_failed)': {
    hello: READY_FOR,
    commit: (m) => ERROR(m.clip_id, 'write_failed', { cause: 'disk_full' }),
    cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }),
  },
  'not found, cancelled with final': { hello: READY_FOR, cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id, final: true }), commit: (m) => SAVED(m.clip_id) },
  'lookup unclear (unconfirmed, D35)': { hello: (m) => ERROR(m.clip_id, 'unconfirmed') },
  'another Koru (other_store)': { hello: (m) => ERROR(m.clip_id, 'other_store') },
  'deleted in Koru (clip_gone)': { hello: (m) => ERROR(m.clip_id, 'clip_gone', { cause: 'trash' }) },
  'Koru unreachable (koru_unavailable)': { hello: (m) => ERROR(m.clip_id, 'koru_unavailable') },
  'the port lost before an answer': { hello: 'drop' },
  'no answer: the 90-second timer': {},
};

const EVENTS = {
  'Try again': (deps) => settle(deps, CLIP),
  Cancel: (deps) => cancelFor(deps, { clipId: CLIP }),
  'browser restart': async (deps) => {
    await recover(deps);
    return tryEachUnsettled(deps);
  },
  'panel open': (deps) => new PanelSession(deps, () => {}).open(),
  'alarm (step 2)': (deps) => onAlarm(deps, `${ALARM_PREFIX}${CLIP}:2`),
};

/** What each state may become, whatever the event and the answer. */
const MAY_BECOME = {
  reading: ['reading', undefined],
  captured: ['captured', undefined],
  sending: ['sending', undefined],
  'sending+commit_sent': ['sending+commit_sent', 'unconfirmed', 'cancelling', 'withdrawn', 'finished'],
  unconfirmed: ['unconfirmed', 'cancelling', 'withdrawn', 'finished', undefined],
  cancelling: ['cancelling', 'withdrawn', 'finished', undefined],
  waiting: ['waiting', undefined],
  failed_kept: ['failed_kept', undefined],
  withdrawn: ['withdrawn'],
  finished: ['finished'],
};

describe('every state of the record against every event, the rules after each', () => {
  for (const state of STATES) {
    for (const [eventName, event] of Object.entries(EVENTS)) {
      for (const [answerName, behave] of Object.entries(ANSWERS)) {
        test(`${state} · ${eventName} · ${answerName}`, async () => {
          const { deps, store, helper, clock } = makeDeps();
          helper.behave = behave;
          const before = recordIn(state);
          await store.put(before);
          let done = false;
          const running = Promise.resolve(event(deps)).then(() => {
            done = true;
          });
          // Without an answer only the timer ends a try; a restart may make
          // more than one.
          for (let i = 0; i < 8 && !done && answerName.startsWith('no answer'); i += 1) {
            await settleTurns();
            clock.advance(90_000);
          }
          await running;
          assert.ok(done);
          const after = await store.get(CLIP);
          assertRules({ before, after, cancelled: eventName === 'Cancel', helper });
          assert.ok(
            MAY_BECOME[state].includes(stateOf(after)),
            `${state} became ${stateOf(after)}`,
          );
          // A record with nothing in Koru never opens a port for these events,
          // and no port is ever opened only to recheck a withdrawn record.
          if (['withdrawn', 'finished', 'reading', 'captured', 'sending', 'waiting', 'failed_kept'].includes(state)) {
            assert.equal(helper.ports.length, 0, `${state} opened a port`);
          }
          // The tries that follow, at 5 s, 30 s and 2 min, keep the rules too.
          await drain(clock);
          assertRules({ before, after: await store.get(CLIP), cancelled: eventName === 'Cancel', helper });
        });
      }
    }
  }
});

// --- What each answer does, named ------------------------------------------

describe('a try again of an unconfirmed save is a whole attempt (D18)', () => {
  test('found: saved with the first try’s result, nothing sent again, listed until seen', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: (m) => REPLAYED(m.clip_id) };
    const result = await settle(deps, CLIP);
    assert.equal(result.outcome, 'saved');
    const r = await store.get(CLIP);
    assert.equal(r.state, 'finished');
    assert.equal(r.result.replayed, true);
    assert.equal(r.unseen, true);
    assert.ok(!hasPage(r));
    assert.ok(!('code' in r));
    const hello = helper.ports[0].sent[0].message;
    assert.equal(hello.workspace_id, WORKSPACE.id);
    assert.equal(hello.koru_store, STORE_ID);
    assert.deepEqual(helper.ports[0].sent.map((s) => s.message.type), ['hello']);
  });

  test('not found: the page is sent again, `commit` once, and saved', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    // As the helper answers a hello that named the workspace (found by hand, S7).
    helper.behave = { hello: READY_FOR, commit: (m) => SAVED(m.clip_id) };
    const result = await settle(deps, CLIP);
    assert.equal(result.outcome, 'saved');
    const types = helper.ports[0].sent.map((s) => s.message.type);
    assert.equal(types[0], 'hello');
    assert.equal(types[1], 'begin');
    assert.equal(types.at(-1), 'commit');
    assert.equal(types.filter((t) => t === 'commit').length, 1);
  });

  test('a refusal while an earlier attempt is unsettled stays unconfirmed, never failed_kept (§20 third round)', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: READY_FOR, commit: (m) => ERROR(m.clip_id, 'write_failed', { cause: 'disk_full' }) };
    const result = await settle(deps, CLIP);
    assert.equal(result.outcome, 'unconfirmed');
    const r = await store.get(CLIP);
    assert.equal(r.state, 'unconfirmed');
    assert.equal(r.code, 'write_failed');
    assert.ok(hasPage(r));
    assert.ok(!store.writes.some((w) => w.state === 'failed_kept'));
  });

  test('another Koru answers: nothing is sent to it, and the record waits as it is', async () => {
    for (const behave of [
      { hello: (m) => ERROR(m.clip_id, 'other_store') },
      { hello: { ...READY, koru_store: 'store-0000000000000000' } },
      { hello: { ...READY, workspace: { id: '55555555-5555-4555-8555-555555555555', name: 'Else' } } },
    ]) {
      const { deps, store, helper } = makeDeps();
      await store.put(recordIn('unconfirmed'));
      helper.behave = behave;
      const result = await settle(deps, CLIP);
      assert.equal(result.outcome, 'unconfirmed');
      assert.deepEqual(helper.ports[0].sent.map((s) => s.message.type), ['hello']);
      assert.equal((await store.get(CLIP)).code, 'other_store');
    }
  });

  test('deleted in Koru since: the page goes, and the row says where it is (D13)', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: (m) => ERROR(m.clip_id, 'clip_gone', { cause: 'trash' }) };
    assert.equal((await settle(deps, CLIP)).outcome, 'gone');
    const r = await store.get(CLIP);
    assert.equal(r.outcome, 'clip_gone');
    assert.ok(!hasPage(r));
    assert.equal(deps.words.row(r).line, "This page is in Koru's Trash");
    assert.deepEqual(deps.words.row(r).actions, []);
  });

  test('two presses while a try runs make one attempt', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: (m) => REPLAYED(m.clip_id) };
    const [a, b] = await Promise.all([settle(deps, CLIP), settle(deps, CLIP)]);
    assert.equal(a, b);
    assert.equal(helper.ports.length, 1);
  });
});

describe('the 90-second timer, on each side of `commit`', () => {
  test('a first save: before `commit` the timer settles it, never unconfirmed; after it, unconfirmed', async () => {
    // Before: Koru answered `ready` and the page never finished going.
    {
      const { deps, store, helper, clock } = makeDeps();
      helper.behave = { hello: READY_FOR };
      deps.page.capture = () => new Promise(() => {});
      const saving = saveTab(deps, TAB);
      await until(() => helper.ports.length === 1 && deps.page.shown.length === 1);
      clock.advance(90_000);
      const r = await saving;
      assert.equal(r.state, 'finished');
      assert.equal(r.outcome, 'not_saved_nothing_kept');
      assert.ok(!helper.ports[0].sent.some((s) => s.message.type === 'commit'));
      void store;
    }
    // After: `commit` went, no answer.
    {
      const { deps, store, helper, clock } = makeDeps();
      helper.behave = { hello: READY_FOR };
      const saving = saveTab(deps, TAB);
      await until(() => helper.ports[0]?.sent.some((s) => s.message.type === 'commit'));
      clock.advance(90_000);
      const r = await saving;
      assert.equal(r.state, 'unconfirmed');
      assert.equal(r.code, 'timeout');
      const commit = helper.ports[0].sent.find((s) => s.message.type === 'commit');
      // `commit_sent` was on disk before `commit` left.
      assert.equal(store.writes[commit.writes - 1].commit_sent, true);
    }
  });

  test('a try again: before `commit` and after it, the record stays unconfirmed', async () => {
    for (const behave of [{}, { hello: READY_FOR }]) {
      const { deps, store, helper, clock } = makeDeps();
      await store.put(recordIn('unconfirmed'));
      helper.behave = behave;
      const trying = settle(deps, CLIP);
      await until(() => helper.ports.length === 1);
      await settleTurns();
      clock.advance(90_000);
      assert.equal((await trying).outcome, 'unconfirmed');
      const r = await store.get(CLIP);
      assert.equal(r.state, 'unconfirmed');
      assert.equal(r.code, 'timeout');
      assert.ok(hasPage(r));
      const commits = helper.ports[0].sent.filter((s) => s.message.type === 'commit').length;
      assert.equal(commits, behave.hello ? 1 : 0);
    }
  });
});

describe('the tries without being asked: at once, 5 s, 30 s, 2 min (D18)', () => {
  test('each on time, by a timer that clears its alarm; then no more', async () => {
    const { deps, helper, clock, alarms } = makeDeps();
    helper.behave = { hello: READY_FOR, commit: 'drop' };
    const first = await saveAndSettle(deps, TAB);
    assert.equal(first.state, 'unconfirmed');
    // The try at once.
    await until(() => helper.ports.length === 2 && alarms.set.size === 1);
    helper.behave = { hello: 'drop' };
    const name = (step) => `${ALARM_PREFIX}${CLIP}:${step}`;
    for (const [step, delay] of [
      [1, 5_000],
      [2, 30_000],
      [3, 120_000],
    ]) {
      assert.deepEqual([...alarms.set.keys()], [name(step)]);
      assert.equal(alarms.set.get(name(step)), clock.now() + delay);
      const ports = helper.ports.length;
      clock.advance(delay - 1);
      await settleTurns();
      assert.equal(helper.ports.length, ports, `step ${step} came early`);
      clock.advance(1);
      await until(() => helper.ports.length === ports + 1);
      assert.ok(alarms.cleared.includes(name(step)));
      await settleTurns();
    }
    assert.equal(alarms.set.size, 0);
    assert.equal(clock.pending(), 0);
  });

  test('after the background was stopped, the alarm alone makes the next try', async () => {
    // The first background: unconfirmed, the try at once, step 1 set.
    const store = new MemoryStore();
    const one = makeDeps({ store });
    one.helper.behave = { hello: READY_FOR, commit: 'drop' };
    await saveAndSettle(one.deps, TAB);
    await until(() => one.helper.ports.length === 2 && one.alarms.set.size === 1);
    const [pending] = [...one.alarms.set.keys()];
    assert.equal(pending, `${ALARM_PREFIX}${CLIP}:1`);
    // Stopped: its timers are gone with it (the fake clock is never moved).
    // A new background, the same records; the browser fires the alarm.
    const two = makeDeps({ store });
    two.helper.behave = { hello: (m) => REPLAYED(m.clip_id) };
    const result = await onAlarm(two.deps, pending);
    assert.equal(result.outcome, 'saved');
    assert.equal(two.helper.ports.length, 1);
    assert.equal((await store.get(CLIP)).state, 'finished');
    assert.equal(two.alarms.set.size, 0);
  });

  test('an alarm that is not a retry is left alone', () => {
    const { deps } = makeDeps();
    assert.equal(onAlarm(deps, 'something-else'), null);
  });

  test('a save left mid-send by a stopped background is unconfirmed at the next start, and tried', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('sending+commit_sent'));
    await store.put(recordIn('sending', { clipId: OTHER }));
    helper.behave = { hello: (m) => REPLAYED(m.clip_id) };
    await recover(deps);
    assert.ok(store.writes.some((w) => w.clip_id === CLIP && w.state === 'unconfirmed' && w.code === 'restart'));
    assert.equal((await store.get(CLIP)).state, 'finished');
    // Without `commit_sent`, nothing was published: it is not unconfirmed.
    assert.equal((await store.get(OTHER)).state, 'sending');
  });

  test('the browser starting tries each unsettled record once', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    await store.put(recordIn('cancelling', { clipId: OTHER }));
    helper.behave = { hello: 'drop' };
    await tryEachUnsettled(deps);
    assert.equal(helper.ports.length, 2);
    assert.equal((await store.get(CLIP)).state, 'unconfirmed');
    assert.equal((await store.get(OTHER)).state, 'cancelling');
  });
});

describe('Cancel on a save Koru may have (D19)', () => {
  test('Koru has it: saved, with Undo, never cancelled (D16)', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: (m) => REPLAYED(m.clip_id) };
    const result = await cancelFor(deps, { clipId: CLIP, tabId: TAB.id });
    assert.equal(result.outcome, 'saved');
    assert.deepEqual(
      deps.page.shown.at(-1).actions.map((a) => a.action),
      ['open', 'undo'],
    );
    assert.deepEqual(
      store.writes.map((w) => w.state),
      ['unconfirmed', 'cancelling', 'finished'],
    );
  });

  test('not found: `cancel` is sent; without `final` the record is withdrawn, its summary kept, its page gone', async () => {
    const { deps, store, helper } = makeDeps();
    const before = recordIn('unconfirmed');
    await store.put(before);
    helper.behave = { hello: READY_FOR, cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) };
    const result = await cancelFor(deps, { clipId: CLIP, tabId: TAB.id });
    assert.equal(result.outcome, 'withdrawn');
    assert.deepEqual(helper.ports[0].sent.map((s) => s.message.type), ['hello', 'cancel']);
    const r = await store.get(CLIP);
    assert.equal(r.state, 'withdrawn');
    assert.deepEqual(r.summary, before.summary);
    assert.deepEqual(r.destination, before.destination);
    assert.equal(r.recheck_counter, 0);
    assert.ok(!hasPage(r));
    // The confirmation closes, and the row goes at once.
    assert.equal(deps.page.hidden, 1);
    assert.equal(deps.words.row(r), null);
  });

  test('`cancelled` with `final`: the record goes', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: READY_FOR, cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id, final: true }) };
    assert.equal((await cancelFor(deps, { clipId: CLIP })).outcome, 'cancelled');
    assert.equal(await store.get(CLIP), undefined);
  });

  test('another Koru answers, or the lookup is unclear: withdrawn just the same', async () => {
    for (const code of ['other_store', 'unconfirmed', 'workspace_gone']) {
      const { deps, store, helper } = makeDeps();
      await store.put(recordIn('unconfirmed'));
      helper.behave = { hello: (m) => ERROR(m.clip_id, code) };
      assert.equal((await cancelFor(deps, { clipId: CLIP })).outcome, 'withdrawn', code);
      assert.equal((await store.get(CLIP)).state, 'withdrawn');
    }
  });

  test('no Koru can be reached: the row says Cancelling… until one can', async () => {
    const { deps, store, helper, clock, alarms } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: 'drop' };
    assert.equal((await cancelFor(deps, { clipId: CLIP })).outcome, 'cancelling');
    const r = await store.get(CLIP);
    assert.equal(r.state, 'cancelling');
    assert.ok(hasPage(r));
    assert.equal(deps.words.row(r).line, 'Cancelling…');
    assert.deepEqual(deps.words.row(r).actions, []);
    // Later Koru answers: the next try, 5 seconds on, is the cancel.
    helper.behave = { hello: READY_FOR, cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) };
    assert.ok(alarms.set.has(`${ALARM_PREFIX}${CLIP}:1`));
    clock.advance(5_000);
    await until(() => helper.ports.length === 2);
    await settleTurns();
    assert.equal((await store.get(CLIP)).state, 'withdrawn');
    assert.equal(alarms.set.size, 0);
  });

  test('Cancel pressed while a try again is sending: `commit` never goes, and the record is withdrawn', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    let pressed;
    helper.behave = {
      hello: () => {
        pressed = cancelFor(deps, { clipId: CLIP });
        return READY;
      },
      cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }),
      commit: (m) => SAVED(m.clip_id),
    };
    const trying = settle(deps, CLIP);
    const result = await trying;
    assert.equal(await pressed, result);
    assert.equal(result.outcome, 'withdrawn');
    const types = helper.ports[0].sent.map((s) => s.message.type);
    assert.ok(!types.includes('commit'));
    assert.equal(types.at(-1), 'cancel');
    assert.equal(helper.ports.length, 1);
  });

  test('Cancel pressed after a try again sent `commit`: what Koru answers decides', async () => {
    for (const [answer, outcome] of [
      [(m) => SAVED(m.clip_id), 'saved'],
      [(m) => ({ type: 'cancelled', clip_id: m.clip_id }), 'withdrawn'],
      ['drop', 'cancelling'],
    ]) {
      const { deps, store, helper } = makeDeps();
      await store.put(recordIn('unconfirmed'));
      helper.behave = {
        hello: READY_FOR,
        commit: () => {
          queueMicrotask(() => cancelFor(deps, { clipId: CLIP }));
          return null;
        },
        cancel: answer,
      };
      assert.equal((await settle(deps, CLIP)).outcome, outcome);
      const types = helper.ports[0].sent.map((s) => s.message.type);
      assert.equal(types.filter((t) => t === 'commit').length, 1);
      assert.equal(types.at(-1), 'cancel');
    }
  });
});

describe('the D35 path: unconfirmed with nothing sent, then Cancel and a restart (PLAN Increment 10)', () => {
  test('stays unconfirmed through a try and a restart; Cancel makes it withdrawn with its summary', async () => {
    const store = new MemoryStore();
    const one = makeDeps({ store });
    const before = recordIn('unconfirmed');
    await store.put(before);
    // A try: the lookup rule answers `unconfirmed` before this attempt sent anything.
    one.helper.behave = { hello: (m) => ERROR(m.clip_id, 'unconfirmed') };
    assert.equal((await settle(one.deps, CLIP)).outcome, 'unconfirmed');
    assert.deepEqual(one.helper.ports[0].sent.map((s) => s.message.type), ['hello']);
    assert.equal((await store.get(CLIP)).state, 'unconfirmed');
    // The background restarts.
    const two = makeDeps({ store });
    two.helper.behave = one.helper.behave;
    await recover(two.deps);
    await tryEachUnsettled(two.deps);
    const kept = await store.get(CLIP);
    assert.equal(kept.state, 'unconfirmed');
    assert.equal(kept.code, 'unconfirmed');
    assert.ok(hasPage(kept));
    assert.ok(!store.writes.some((w) => w.state === 'failed_kept'));
    // Cancel.
    assert.equal((await cancelFor(two.deps, { clipId: CLIP })).outcome, 'withdrawn');
    const r = await store.get(CLIP);
    assert.equal(r.state, 'withdrawn');
    assert.deepEqual(r.summary, before.summary);
    assert.ok(!hasPage(r));
  });
});

describe('withdrawn saves, rechecked on every contact (D19; §20 third and fourth rounds)', () => {
  test('every hello carries the 20 checked longest ago; none is dropped; 201 are all visited within 11 contacts', async () => {
    const store = new MemoryStore();
    const ids = [];
    for (let i = 0; i < 201; i += 1) {
      const id = `${String(i).padStart(8, '0')}-0000-4000-8000-000000000000`;
      ids.push(id);
      await store.put(recordIn('withdrawn', { clipId: id, clickedAt: 1_798_000_000_000 + i }));
    }
    const oldest = ids[0];
    const seen = new Set();
    let found = null;
    for (let contact = 1; contact <= 11; contact += 1) {
      const clip = `ffffffff-0000-4000-8000-${String(contact).padStart(12, '0')}`;
      const { deps, helper } = makeDeps({ store, ids: [clip] });
      helper.behave = {
        hello: (m) => {
          assert.ok(m.recheck.length <= 20);
          for (const r of m.recheck) seen.add(r.clip_id);
          return {
            ...READY,
            rechecked: m.recheck.map((r) =>
              // The oldest was published late: from contact 6 on, Koru has it.
              r.clip_id === oldest && contact >= 6
                ? { clip_id: r.clip_id, answer: 'saved', workspace: WORKSPACE }
                : { clip_id: r.clip_id, answer: 'absent' },
            ),
          };
        },
        commit: (m) => SAVED(m.clip_id),
      };
      await saveTab(deps, { ...TAB, id: contact });
      if ((await store.get(oldest)).state === 'finished') found ??= contact;
    }
    assert.equal(seen.size, 201);
    assert.ok(found !== null && found <= 11, `the oldest came back at contact ${found}`);
    const back = await store.get(oldest);
    assert.equal(back.returned, true);
    assert.equal(back.unseen, true);
    // `absent` never deleted one: 200 are still withdrawn.
    assert.equal((await store.byState(['withdrawn'])).length, 200);
  });

  test('`absent` and `elsewhere` keep it, `gone` and `never` let it go, `saved` brings it back', async () => {
    const store = new MemoryStore();
    const answers = { absent: null, elsewhere: null, gone: null, never: null, saved: null };
    const id = (i) => `${String(i).padStart(8, '0')}-1111-4111-8111-111111111111`;
    const names = Object.keys(answers);
    for (const [i] of names.entries()) await store.put(recordIn('withdrawn', { clipId: id(i) }));
    const { deps, helper } = makeDeps({ store, ids: [CLIP] });
    helper.behave = {
      hello: (m) => ({
        ...READY,
        rechecked: m.recheck.map((r) => {
          const answer = names[Number(r.clip_id.slice(0, 8))];
          return answer === 'saved'
            ? { clip_id: r.clip_id, answer, workspace: WORKSPACE }
            : { clip_id: r.clip_id, answer };
        }),
      }),
      commit: (m) => SAVED(m.clip_id),
    };
    await saveTab(deps, TAB);
    assert.equal((await store.get(id(0))).state, 'withdrawn');
    assert.equal((await store.get(id(0))).recheck_counter, 1);
    assert.equal((await store.get(id(1))).state, 'withdrawn');
    assert.equal(await store.get(id(2)), undefined);
    assert.equal(await store.get(id(3)), undefined);
    assert.equal((await store.get(id(4))).state, 'finished');
  });

  test('an old request arriving late (§20 third round): withdrawn, then found by an unrelated save, saved with Undo', async () => {
    const store = new MemoryStore();
    const one = makeDeps({ store });
    await store.put(recordIn('unconfirmed'));
    one.helper.behave = { hello: READY_FOR, cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) };
    await cancelFor(one.deps, { clipId: CLIP });
    assert.equal((await store.get(CLIP)).state, 'withdrawn');
    const two = makeDeps({ store, ids: [OTHER] });
    two.helper.behave = {
      hello: (m) => ({
        ...READY,
        rechecked: m.recheck.map((r) => ({ clip_id: r.clip_id, answer: 'saved', workspace: WORKSPACE })),
      }),
      commit: (m) => SAVED(m.clip_id),
    };
    await saveTab(two.deps, TAB);
    const r = await store.get(CLIP);
    assert.equal(r.state, 'finished');
    assert.deepEqual(
      two.deps.words.row(r).actions.map((a) => a.action),
      ['open', 'undo'],
    );
    assert.equal(needsYouCount([r]), 1);
  });

  test('committed just before the limit, the answer lost, then Cancel: unconfirmed, then saved with Undo (§20 third round)', async () => {
    const { deps, store, helper, clock } = makeDeps();
    helper.behave = { hello: READY_FOR };
    const saving = saveTab(deps, TAB);
    await until(() => helper.ports[0]?.sent.some((s) => s.message.type === 'commit'));
    clock.advance(90_000);
    assert.equal((await saving).state, 'unconfirmed');
    helper.behave = { hello: (m) => REPLAYED(m.clip_id) };
    assert.equal((await cancelFor(deps, { clipId: CLIP })).outcome, 'saved');
    const r = await store.get(CLIP);
    assert.equal(r.state, 'finished');
    assert.ok(!store.writes.some((w) => w.state === 'failed_kept'));
  });

  test('one send: the retry is refused while the first is held; the next contact finds it (§20 fourth round)', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: READY_FOR, commit: (m) => ERROR(m.clip_id, 'write_failed', { cause: 'store' }) };
    await settle(deps, CLIP);
    assert.equal((await store.get(CLIP)).state, 'unconfirmed');
    helper.behave = { hello: (m) => REPLAYED(m.clip_id) };
    await settle(deps, CLIP);
    assert.equal((await store.get(CLIP)).state, 'finished');
  });
});

describe('D38: cancelled while unconfirmed, the browser restarts, the page arrives late', () => {
  test('Saved with parts missing with the original counts, Open and Undo, the mark, and no page bytes', async () => {
    // An article with pictures, one of which the page could not give, and
    // more text than the limit.
    const reading = articleReading({ words: 40, pictures: 3 });
    reading.article.images[1].url = 'data:image/png;base64,AAAA';
    reading.article.markdown = `# A headline\n\n![a](koru-clip:0)\n\n![b](koru-clip:1)\n\n![c](koru-clip:2)\n\n${'A long paragraph of words. '.repeat(40)}\n\n${'Another one. '.repeat(40)}\n`;
    const capture = limitStored(processCapture(reading, { locale: 'en' }), 700).capture;
    assert.equal(capture.summary.text_cut, true);
    assert.equal(capture.summary.pictures_total, 3);
    assert.equal(capture.summary.pictures_missing, 1);

    const store = new MemoryStore();
    const one = makeDeps({ store });
    await store.put(recordIn('unconfirmed', { capture }));
    one.helper.behave = { hello: READY_FOR, cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) };
    await cancelFor(one.deps, { clipId: CLIP });
    assert.equal((await store.get(CLIP)).state, 'withdrawn');

    // The browser restarts: nothing opens a port only to recheck.
    const two = makeDeps({ store });
    await recover(two.deps);
    await tryEachUnsettled(two.deps);
    await new PanelSession(two.deps, () => {}).open();
    assert.equal(two.helper.ports.length, 0);

    // The publication arrives late; the next save's contact rechecks it.
    const three = makeDeps({ store, ids: [OTHER] });
    three.helper.behave = {
      hello: (m) => ({
        ...READY,
        rechecked: m.recheck.map((r) => ({ clip_id: r.clip_id, answer: 'saved', workspace: WORKSPACE })),
      }),
      commit: (m) => SAVED(m.clip_id),
    };
    await saveTab(three.deps, TAB);
    const r = await store.get(CLIP);
    assert.equal(r.state, 'finished');
    assert.equal(r.outcome, 'saved_missing');
    assert.ok(!hasPage(r));
    const row = three.deps.words.row(r);
    assert.equal(row.line, 'Web clips in Reading · Saved with parts missing');
    assert.deepEqual(row.reasons, [
      '1 of 3 pictures could not be kept.',
      'The page was too long, and the end of its text could not be kept.',
    ]);
    assert.deepEqual(
      row.actions.map((a) => a.label),
      ['Open in Koru', 'Undo'],
    );
    assert.equal(needsYouCount(await store.list()), 1);
  });
});

describe('the panel’s rows (design/Panel.dc.html; Q12)', () => {
  test('an unconfirmed row resolves in place, keeps its place until the panel closes, then leaves', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed', { clickedAt: 2 }));
    await store.put(recordIn('cancelling', { clipId: OTHER, clickedAt: 1 }));
    helper.behave = { hello: 'drop' };
    const drawn = [];
    const session = new PanelSession(deps, (m) => drawn.push(m));
    // The panel opens: its rows, and a try of each (D18), which fails.
    await session.open();
    assert.deepEqual(
      drawn[0].rows.map((r) => [r.title, r.line, r.actions.map((a) => a.label)]),
      [
        ['A headline', 'Web clips in Reading · Koru has not confirmed this save.', ['Try again', 'Cancel']],
        ['A headline', 'Cancelling…', []],
      ],
    );
    assert.equal(drawn[0].panel.title, 'Recent saves');
    assert.equal(needsYouCount(await store.list()), 1);
    // Try again, and this time Koru has it.
    helper.behave = { hello: (m) => REPLAYED(m.clip_id) };
    await session.press({ clip_id: CLIP, action: 'retry' });
    await session.refresh();
    const now = drawn.at(-1).rows;
    assert.equal(now[0].clip_id, CLIP);
    assert.equal(now[0].line, 'Web clips in Reading · Saved');
    assert.deepEqual(
      now[0].actions.map((a) => a.label),
      ['Open in Koru', 'Undo'],
    );
    assert.equal(now[1].clip_id, OTHER);
    // A plain Saved asks nothing more: the mark is for the other row only (none).
    assert.equal(needsYouCount(await store.list()), 0);
    // The panel closes: the resolved row has been seen, and leaves.
    await session.close();
    const again = [];
    await new PanelSession(deps, (m) => again.push(m)).refresh();
    assert.deepEqual(
      again[0].rows.map((r) => r.clip_id),
      [OTHER],
    );
  });

  test('Cancel on a row: the row goes at once, not kept until close (D19)', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('unconfirmed'));
    helper.behave = { hello: READY_FOR, cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) };
    const drawn = [];
    const session = new PanelSession(deps, (m) => drawn.push(m));
    await session.refresh();
    await session.press({ clip_id: CLIP, action: 'cancel' });
    await session.refresh();
    assert.deepEqual(drawn.at(-1).rows, []);
    assert.equal(drawn.at(-1).panel.empty, 'Pages you save from this browser appear here.');
  });

  test('Undo on a returned row: it says so in place until close, and the mark clears', async () => {
    const { deps, store, helper } = makeDeps();
    const r = toSaved(recordIn('unconfirmed'), SAVED(CLIP));
    await store.put({ ...r, unseen: true, returned: true });
    assert.equal(needsYouCount(await store.list()), 1);
    helper.behave = { hello: (m) => ({ type: 'undone', clip_id: m.clip_id }) };
    const drawn = [];
    const session = new PanelSession(deps, (m) => drawn.push(m));
    await session.refresh();
    await session.press({ clip_id: CLIP, action: 'undo' });
    assert.equal(drawn.at(-1).rows[0].line, "Moved to Koru's Trash");
    assert.deepEqual(drawn.at(-1).rows[0].actions, []);
    assert.equal(await store.get(CLIP), undefined);
    assert.equal(needsYouCount(await store.list()), 0);
    await session.close();
  });

  test('the mark: unconfirmed, and a result not yet shown that came back or is missing parts', () => {
    const words = makeWords(englishGetMessage(), { locale: 'en', dir: 'ltr' });
    assert.equal(words.buttonTitle(0), 'Save to Koru');
    assert.equal(words.buttonTitle(1), 'Koru: 1 page needs you');
    assert.equal(words.buttonTitle(2), 'Koru: 2 pages need you');
    const saved = toSaved(recordIn('unconfirmed'), SAVED(CLIP));
    assert.equal(needsYouCount([recordIn('unconfirmed')]), 1);
    assert.equal(needsYouCount([recordIn('cancelling'), recordIn('withdrawn')]), 0);
    assert.equal(needsYouCount([{ ...saved, unseen: true }]), 0);
    assert.equal(needsYouCount([{ ...saved, unseen: true, returned: true }]), 1);
    assert.equal(needsYouCount([{ ...saved, returned: true }]), 0);
    assert.equal(needsYouCount([{ ...saved, outcome: 'saved_missing', unseen: true }]), 1);
  });

  test('the unconfirmed confirmation carries Try again and Cancel (design/Confirmation.dc.html)', () => {
    const words = makeWords(englishGetMessage(), { locale: 'en', dir: 'ltr' });
    const view = words.forRecord(recordIn('unconfirmed'));
    assert.equal(view.title, 'Koru has not confirmed this save.');
    assert.equal(view.clip_id, CLIP);
    assert.deepEqual(
      view.actions.map((a) => [a.action, a.label]),
      [
        ['retry', 'Try again'],
        ['cancel', 'Cancel'],
      ],
    );
  });
});

describe('records written by an earlier build of this branch', () => {
  test('an unconfirmed record with no `code`, `unseen` or counter is tried, cancelled and listed', async () => {
    const { deps, store, helper } = makeDeps();
    const old = recordIn('unconfirmed');
    delete old.code;
    await store.put(old);
    helper.behave = { hello: READY_FOR, cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) };
    assert.equal(deps.words.row(old).line, 'Web clips in Reading · Koru has not confirmed this save.');
    assert.equal((await cancelFor(deps, { clipId: CLIP })).outcome, 'withdrawn');
    const w = await store.get(CLIP);
    delete w.recheck_counter;
    await store.put(w);
    const { deps: next, helper: h2 } = makeDeps({ store, ids: [OTHER] });
    h2.behave = { hello: READY_FOR, commit: (m) => SAVED(m.clip_id) };
    await saveTab(next, TAB);
    assert.deepEqual(
      h2.ports[0].sent[0].message.recheck.map((r) => r.clip_id),
      [CLIP],
    );
  });

  test('a finished record from before has no `unseen`: it is not listed and wants no mark', async () => {
    const { store } = makeDeps();
    const r = toSaved(recordIn('unconfirmed'), SAVED(CLIP));
    await store.put(r);
    assert.equal(needsYouCount(await store.list()), 0);
  });
});

test('retryFrom stops at a settled record', async () => {
  const { deps, store, helper, alarms } = makeDeps();
  await store.put(recordIn('finished'));
  const result = await retryFrom(deps, CLIP, 0);
  assert.equal(result.outcome, 'settled');
  assert.equal(helper.ports.length, 0);
  assert.equal(alarms.set.size, 0);
});
