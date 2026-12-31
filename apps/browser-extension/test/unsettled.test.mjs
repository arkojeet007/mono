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
  tryAgain,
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
const OTHER_WORKSPACE = { id: '55555555-5555-4555-8555-555555555555', name: 'Projects' };
const WORKSPACES = [WORKSPACE, OTHER_WORKSPACE];
/** The workspace Koru proposed at the click for a clip in doubt. */
const PROPOSED = { workspace_id: OTHER_WORKSPACE.id, workspace_name: OTHER_WORKSPACE.name, koru_store: STORE_ID };
/** Koru's answer to a `hello` that named no workspace, with `workspace` in front. */
const READY_IN = (workspace) => ({ ...READY, workspace });
/**
 * `ready` as the helper gives it: to a `hello` that named a workspace, that
 * workspace and no figure (vector H15); otherwise the one in front.
 */
const READY_FOR = (m) =>
  m.workspace_id
    ? { ...READY_NAMED, workspace: WORKSPACES.find((w) => w.id === m.workspace_id) ?? WORKSPACE }
    : READY;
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
  // A kept page that never had a destination (D14): Koru's answer came after
  // a change of workspace, the background restarted, or Koru was not reached.
  if (state.endsWith(', no destination') || state === 'waiting, not set up') {
    r = toCaptured(r, capture);
    if (state === 'captured, no destination') return r;
    if (state === 'waiting, no destination') return toWaiting(r, { reason: 'destination', proposed: PROPOSED });
    if (state === 'waiting, not set up') return toWaiting(r, { reason: 'needs_setup' });
    if (state === 'failed_kept, no destination') return toFailedKept(r, { code: 'koru_unavailable' });
  }
  r = withDestination(r, { workspaceId: WORKSPACE.id, workspaceName: WORKSPACE.name, koruStore: STORE_ID });
  r = toCaptured(r, capture);
  if (state === 'captured') return r;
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
function assertRules({ before, after, cancelled, helper, shown = null }) {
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
  // A page goes only to the destination it already had, or, if it had none,
  // to the workspace the person was shown and accepted (D14).
  const allowed = before.destination ?? shown;
  for (const port of helper.ports) {
    const hello = port.sent.find((s) => s.message.type === 'hello')?.message;
    if (port.sent.some((s) => s.message.type === 'begin' && s.message.clip_id === before.clip_id)) {
      assert.ok(allowed, `a ${before.state} page with no destination was sent unasked`);
      assert.equal(hello.workspace_id, allowed.workspace_id, 'sent to a workspace the person was not shown');
      assert.equal(hello.koru_store, allowed.koru_store, 'sent to another Store');
    }
  }
  if (!before.destination && after?.destination) {
    assert.ok(shown, 'a destination given without the person answering');
    assert.equal(after.destination.workspace_id, shown.workspace_id);
    assert.equal(after.destination.koru_store, shown.koru_store);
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
  'captured, no destination',
  'sending',
  'sending+commit_sent',
  'unconfirmed',
  'cancelling',
  'waiting, no destination',
  'waiting, not set up',
  'failed_kept',
  'failed_kept, no destination',
  'withdrawn',
  'finished',
];

/** What the helper does on the port the event opens. */
const ANSWERS = {
  'found (saved, replayed)': { hello: (m) => REPLAYED(m.clip_id) },
  'not found, then saved': { hello: READY_FOR, commit: (m) => SAVED(m.clip_id), cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) },
  'Koru has B in front, then saved': {
    hello: (m) => (m.workspace_id ? READY_FOR(m) : READY_IN(OTHER_WORKSPACE)),
    commit: (m) => SAVED(m.clip_id),
    cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }),
  },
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

/**
 * The panel opened, and the person answered its question with `choice`, if
 * one was drawn. Resolves to the target the question named, or null.
 */
async function answerInPanel(deps, choice) {
  const drawn = [];
  const session = new PanelSession(deps, (message) => drawn.push(message));
  await session.open();
  const question = drawn.at(-1)?.question ?? null;
  if (!question) return null;
  const shown = session.question.target;
  await session.answer({ question: question.id, choice });
  return shown;
}

const EVENTS = {
  'Try again': (deps) => tryAgain(deps, CLIP),
  Cancel: (deps) => cancelFor(deps, { clipId: CLIP }),
  'browser restart': async (deps) => {
    await recover(deps);
    return tryEachUnsettled(deps);
  },
  'panel open': (deps) => new PanelSession(deps, () => {}).open(),
  'alarm (step 2)': (deps) => onAlarm(deps, `${ALARM_PREFIX}${CLIP}:2`),
  'Save, in the panel': (deps) => answerInPanel(deps, 'save'),
  'Discard, in the panel': (deps) => answerInPanel(deps, 'discard'),
};

/** What each state may become, whatever the event and the answer. */
const MAY_BECOME = {
  // A background restarted: the page's reading went with it.
  reading: ['reading', 'finished', undefined],
  // Sent again at a restart; let go only on Cancel.
  captured: ['captured', 'failed_kept', 'unconfirmed', 'finished', undefined],
  // Never sent: it waits for the person once nothing can fix a destination.
  'captured, no destination': ['captured', 'waiting', undefined],
  sending: ['sending', 'failed_kept', 'unconfirmed', 'finished', undefined],
  'sending+commit_sent': ['sending+commit_sent', 'unconfirmed', 'cancelling', 'withdrawn', 'finished'],
  unconfirmed: ['unconfirmed', 'cancelling', 'withdrawn', 'finished', undefined],
  cancelling: ['cancelling', 'withdrawn', 'finished', undefined],
  'waiting, no destination': ['waiting', 'failed_kept', 'unconfirmed', 'finished', undefined],
  'waiting, not set up': ['waiting', 'failed_kept', 'unconfirmed', 'finished', undefined],
  failed_kept: ['failed_kept', 'unconfirmed', 'finished', undefined],
  'failed_kept, no destination': ['failed_kept', 'waiting', 'finished', undefined],
  withdrawn: ['withdrawn'],
  finished: ['finished'],
};

/** Events after which no port may be opened for a record in `state`. */
function opensNoPort(state, eventName) {
  if (['withdrawn', 'finished', 'reading', 'captured, no destination'].includes(state)) return true;
  // Nothing of a kept page is with Koru: Cancel lets it go without asking.
  const kept = ['captured', 'sending', 'waiting, no destination', 'waiting, not set up', 'failed_kept', 'failed_kept, no destination'];
  if (kept.includes(state) && eventName === 'Cancel') return true;
  // A kept page with a destination is sent again only at a restart or on Try again.
  if (['captured', 'sending', 'failed_kept'].includes(state)) {
    return !['browser restart', 'Try again'].includes(eventName);
  }
  return false;
}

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
          let shown = null;
          const running = Promise.resolve(event(deps)).then((value) => {
            done = true;
            if (eventName.startsWith('Save')) shown = value;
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
          const cancelled = eventName === 'Cancel' || eventName.startsWith('Discard');
          assertRules({ before, after, cancelled, helper, shown });
          assert.ok(
            MAY_BECOME[state].includes(stateOf(after)),
            `${state} became ${stateOf(after)}`,
          );
          // No port is opened only to recheck a withdrawn record, nor for a
          // record whose event has nothing to ask Koru.
          if (opensNoPort(state, eventName)) {
            assert.equal(helper.ports.length, 0, `${state} opened a port on ${eventName}`);
          }
          // The tries that follow, at 5 s, 30 s and 2 min, keep the rules too.
          await drain(clock);
          assertRules({ before, after: await store.get(CLIP), cancelled, helper, shown });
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
    // Without `commit_sent`, nothing was published: it is never unconfirmed,
    // and is sent again (TECHNICAL §7, `sending`, "Without: sent again";
    // Increment 11). Here Koru has it.
    assert.ok(!store.writes.some((w) => w.clip_id === OTHER && w.state === 'unconfirmed'));
    assert.equal((await store.get(OTHER)).state, 'finished');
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
      '3 of 3 pictures could not be kept.',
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

// --- When the destination is in doubt (PLAN Increment 11, S9; D14) --------

/** Every `begin` any port carried, with the workspace its `hello` named. */
const begins = (helper) =>
  helper.ports
    .filter((p) => p.sent.some((s) => s.message.type === 'begin'))
    .map((p) => p.sent.find((s) => s.message.type === 'hello').message.workspace_id);

/** A panel session whose drawn messages are kept. */
function openPanel(deps) {
  const drawn = [];
  const session = new PanelSession(deps, (message) => drawn.push(message));
  return { session, drawn, last: () => drawn.at(-1) };
}

const READY_AFTER_THE_CLICK = { ...READY_IN(OTHER_WORKSPACE), settled_for_ms: 0 };

describe('the three causes reach the panel’s question, and nothing is sent before it is answered (D14)', () => {
  test('Koru’s answer is newer than the click: the page is kept, the panel names the workspace now in front', async () => {
    const { deps, store, helper } = makeDeps();
    // The front changed just after the click: settled for 0 ms.
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY_AFTER_THE_CLICK), commit: (m) => ({ ...SAVED(m.clip_id), workspace: OTHER_WORKSPACE }) };
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'waiting');
    assert.equal(record.reason, 'destination');
    assert.equal(record.destination, null);
    assert.ok(record.markdown, 'the page is kept');
    assert.deepEqual(begins(helper), [], 'nothing sent at the click');

    const { session, last } = openPanel(deps);
    await session.open();
    const q = last().question;
    assert.equal(q.heading, '1 page is waiting');
    assert.equal(q.ask, 'Save it to Web clips in Projects?');
    assert.deepEqual([q.save, q.discard], ['Save it', 'Discard']);
    assert.deepEqual(q.pages, [{ clip_id: CLIP, title: 'A headline', line: 'example.org · kept on this computer' }]);
    assert.deepEqual(begins(helper), [], 'nothing sent by asking');

    await session.answer({ question: q.id, choice: 'save' });
    assert.deepEqual(begins(helper), [OTHER_WORKSPACE.id], 'sent once, to the workspace named');
    const after = await store.get(CLIP);
    assert.equal(after.state, 'finished');
    assert.equal(after.destination.workspace_id, OTHER_WORKSPACE.id);
    assert.equal(after.unseen, true, 'its row shows Saved until the panel closes');
  });

  test('the background restarted between the click and Koru’s answer: the page is kept, and the panel asks', async () => {
    const first = makeDeps();
    // Koru has not answered when the page is read: it is kept at once, with no destination.
    first.helper.behave = {};
    const saving = saveTab(first.deps, TAB);
    await until(() => first.store.writes.some((w) => w.state === 'captured'));
    const kept = await first.store.get(CLIP);
    assert.equal(kept.state, 'captured');
    assert.equal(kept.destination, null);
    first.clock.advance(90_000);
    await saving;

    // A new background, with that record on disk: nothing can measure the
    // time since the click, so nothing can fix a destination.
    const { deps, store, helper } = makeDeps();
    await store.put(kept);
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY), commit: (m) => SAVED(m.clip_id) };
    await recover(deps);
    assert.equal((await store.get(CLIP)).state, 'waiting');
    assert.equal(helper.ports.length, 0, 'no port at the restart');
    // The confirmation closed when the old background's port dropped
    // (confirmation.test.mjs); the page shows through the mark and the panel.
    assert.equal(needsYouCount(await store.list()), 1, 'the needs-you mark');

    const { session, last } = openPanel(deps);
    await session.open();
    assert.equal(last().question.ask, 'Save it to Web clips in Reading?');
    assert.deepEqual(begins(helper), []);
    await session.answer({ question: last().question.id, choice: 'save' });
    assert.deepEqual(begins(helper), [WORKSPACE.id]);
  });

  test('Koru could not be reached at the click: Not saved with Try again, which asks before anything is sent', async () => {
    const { deps, store, helper } = makeDeps();
    helper.behave = { hello: (m) => ERROR(m.clip_id, 'koru_unavailable') };
    const record = await saveTab(deps, TAB);
    assert.equal(record.state, 'failed_kept');
    assert.equal(record.destination, null);
    const notSaved = deps.page.shown.at(-1);
    assert.equal(notSaved.title, 'Not saved');
    assert.deepEqual(notSaved.actions.map((a) => a.action), ['retry']);

    // Koru is up now. Try again on the confirmation asks; it does not send.
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY), commit: (m) => SAVED(m.clip_id) };
    const hiddenBefore = deps.page.hidden;
    const result = await tryAgain(deps, CLIP, { tabId: TAB.id });
    assert.equal(result.outcome, 'ask');
    assert.equal(result.target.workspace_id, WORKSPACE.id);
    assert.equal(deps.page.hidden, hiddenBefore + 1, 'the confirmation closes: the panel asks');
    assert.equal((await store.get(CLIP)).state, 'waiting');
    assert.deepEqual(begins(helper), []);

    // A second Try again still only asks.
    await tryAgain(deps, CLIP);
    assert.deepEqual(begins(helper), []);

    const { session, last } = openPanel(deps);
    await session.open();
    await session.answer({ question: last().question.id, choice: 'save' });
    assert.deepEqual(begins(helper), [WORKSPACE.id]);
    assert.equal((await store.get(CLIP)).state, 'finished');
  });

  test('Try again on the panel’s Not saved row turns it into the question, in place', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('failed_kept, no destination'));
    helper.behave = { hello: (m) => ERROR(m.clip_id, 'koru_unavailable') };
    const { session, last } = openPanel(deps);
    await session.open();
    assert.equal(last().question, null);
    assert.equal(last().rows[0].line, 'Not saved, the page is kept');
    assert.deepEqual(last().rows[0].actions.map((a) => a.label), ['Try again', 'Cancel']);

    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY) };
    await session.press({ clip_id: CLIP, action: 'retry' });
    assert.equal(last().rows.length, 0);
    assert.equal(last().question.ask, 'Save it to Web clips in Reading?');
    assert.deepEqual(begins(helper), []);
  });
});

describe('no path sends a page to a workspace the person was not shown', () => {
  test('the front changes after the question is drawn: the page goes to the one shown', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('waiting, no destination'));
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY) };
    const { session, last } = openPanel(deps);
    await session.open();
    const shown = last().question;
    assert.equal(shown.ask, 'Save it to Web clips in Reading?');
    // Koru now has another workspace in front; the person answers what they saw.
    helper.behave = {
      hello: (m) => (m.workspace_id ? READY_FOR(m) : READY_IN(OTHER_WORKSPACE)),
      commit: (m) => SAVED(m.clip_id),
    };
    await session.answer({ question: shown.id, choice: 'save' });
    assert.deepEqual(begins(helper), [WORKSPACE.id]);
  });

  test('a page that arrives after the question was drawn is not sent with its answer', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('waiting, no destination'));
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY), commit: (m) => SAVED(m.clip_id) };
    const { session, last } = openPanel(deps);
    await session.open();
    const shown = last().question;
    await store.put(recordIn('waiting, no destination', { clipId: OTHER }));
    await session.refresh();
    // The old question is gone from the screen: its answer does nothing.
    assert.equal((await session.answer({ question: shown.id, choice: 'save' })).outcome, 'stale');
    assert.deepEqual(begins(helper), []);
    assert.equal(last().question.heading, '2 pages are waiting');
    assert.equal(last().question.ask, 'Save them to Web clips in Reading?');
    assert.equal(last().question.save, 'Save them');
    await session.answer({ question: last().question.id, choice: 'save' });
    assert.deepEqual(begins(helper), [WORKSPACE.id, WORKSPACE.id]);
  });

  test('an answer naming no question on screen, or another choice, does nothing', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('waiting, no destination'));
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY), commit: (m) => SAVED(m.clip_id) };
    const { session, last } = openPanel(deps);
    await session.open();
    const id = last().question.id;
    for (const forged of [
      { question: `${STORE_ID}|${OTHER_WORKSPACE.id}|${CLIP}`, choice: 'save' },
      { question: undefined, choice: 'save' },
      { question: id, choice: 'send' },
    ]) {
      assert.equal((await session.answer(forged)).outcome, 'stale');
    }
    assert.deepEqual(begins(helper), []);
    assert.equal((await store.get(CLIP)).destination, null);
  });

  test('the alarms, a restart and the browser starting never send a page with no destination', async () => {
    const { deps, store, helper, clock } = makeDeps();
    await store.put(recordIn('waiting, no destination'));
    await store.put(recordIn('failed_kept, no destination', { clipId: OTHER }));
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY), commit: (m) => SAVED(m.clip_id) };
    await recover(deps);
    await tryEachUnsettled(deps);
    await onAlarm(deps, `${ALARM_PREFIX}${CLIP}:1`);
    await onAlarm(deps, `${ALARM_PREFIX}${OTHER}:2`);
    await drain(clock);
    assert.equal(helper.ports.length, 0);
    assert.equal((await store.get(CLIP)).state, 'waiting');
    assert.equal((await store.get(OTHER)).state, 'failed_kept');
  });

  test('a page with a destination is tried again only to that destination, never asked about', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('failed_kept'));
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY_IN(OTHER_WORKSPACE)), commit: (m) => SAVED(m.clip_id) };
    const result = await tryAgain(deps, CLIP, { tabId: TAB.id });
    assert.equal(result.outcome, 'saved');
    assert.deepEqual(begins(helper), [WORKSPACE.id]);
    assert.equal(deps.page.shown.at(-1).title, 'Saved to Web clips');
  });

  test('another Koru answering the person’s answer sends nothing, and the page keeps the workspace shown', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('waiting, no destination'));
    helper.behave = { hello: (m) => (m.workspace_id ? ERROR(m.clip_id, 'other_store') : READY) };
    const { session, last } = openPanel(deps);
    await session.open();
    await session.answer({ question: last().question.id, choice: 'save' });
    assert.deepEqual(begins(helper), []);
    const after = await store.get(CLIP);
    assert.equal(after.state, 'failed_kept');
    assert.equal(after.destination.workspace_id, WORKSPACE.id);
    assert.ok(after.markdown);
  });
});

describe('the panel’s question, otherwise', () => {
  test('a page that comes to wait while the panel is open is asked about, once', async () => {
    const { deps, store, helper } = makeDeps();
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY) };
    const { session, last } = openPanel(deps);
    await session.open();
    assert.equal(last().question, null);
    assert.equal(helper.ports.length, 0, 'nothing to ask about: Koru is not asked');
    await store.put(recordIn('waiting, no destination'));
    await session.refresh();
    await until(() => last().question);
    assert.equal(last().question.ask, 'Save it to Web clips in Reading?');
    await session.refresh();
    await session.refresh();
    assert.equal(helper.ports.length, 1, 'asked once');
    assert.deepEqual(begins(helper), []);
  });

  test('the panel opened as a restarted background finds a kept page: the question, not a Not saved row', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('captured, no destination'));
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY) };
    const { session, last } = openPanel(deps);
    // The panel connects while recovery is under way, as when opening it
    // is what started the background.
    const opening = session.open();
    await recover(deps);
    await session.refresh();
    await opening;
    await until(() => last().question);
    assert.equal(last().question.ask, 'Save it to Web clips in Reading?');
    assert.deepEqual(last().rows, []);
    assert.deepEqual(begins(helper), []);
  });

  test('Koru cannot be asked when the panel opens: each waiting page is a Not saved row, and Try again asks', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('waiting, no destination'));
    helper.behave = { hello: 'drop' };
    const { session, last } = openPanel(deps);
    await session.open();
    assert.equal(last().question, null);
    assert.equal(last().rows[0].line, 'Not saved, the page is kept');
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY) };
    await session.press({ clip_id: CLIP, action: 'retry' });
    assert.equal(last().question.ask, 'Save it to Web clips in Reading?');
    assert.deepEqual(begins(helper), []);
  });

  test('Discard lets the pages go, and nothing is sent', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('waiting, no destination'));
    await store.put(recordIn('waiting, not set up', { clipId: OTHER }));
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY) };
    const { session, last } = openPanel(deps);
    await session.open();
    assert.equal(last().question.heading, '2 pages are waiting');
    await session.answer({ question: last().question.id, choice: 'discard' });
    assert.equal(await store.get(CLIP), undefined);
    assert.equal(await store.get(OTHER), undefined);
    assert.deepEqual(begins(helper), []);
    assert.equal(last().question, null);
  });

  test('Cancel while the answered page is sent: before commit it goes; after, Koru is asked (D16, D19)', async () => {
    const before = makeDeps();
    await before.store.put(recordIn('waiting, no destination'));
    before.helper.behave = { hello: (m) => (m.workspace_id ? undefined : READY) };
    const one = openPanel(before.deps);
    await one.session.open();
    // Koru has not answered the attempt yet when Cancel is pressed.
    const answering = one.session.answer({ question: one.last().question.id, choice: 'save' });
    await until(() => before.helper.ports.length === 2);
    await cancelFor(before.deps, { clipId: CLIP });
    await answering;
    assert.equal(await before.store.get(CLIP), undefined);
    assert.ok(!before.helper.ports.some((p) => p.sent.some((s) => s.message.type === 'commit')));

    const after = makeDeps();
    await after.store.put(recordIn('waiting, no destination'));
    after.helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY), cancel: (m) => ({ type: 'cancelled', clip_id: m.clip_id }) };
    const two = openPanel(after.deps);
    await two.session.open();
    const sending = two.session.answer({ question: two.last().question.id, choice: 'save' });
    await until(() => after.helper.ports.some((p) => p.sent.some((s) => s.message.type === 'commit')));
    await cancelFor(after.deps, { clipId: CLIP });
    await sending;
    // `cancelled` without `final`: nothing in Koru, and nothing earlier unsettled.
    assert.equal(await after.store.get(CLIP), undefined);
  });

  test('the needs-you mark counts pages waiting for the person and pages not saved', () => {
    assert.equal(
      needsYouCount([
        recordIn('waiting, no destination'),
        recordIn('failed_kept', { clipId: OTHER }),
        recordIn('failed_kept, no destination', { clipId: '2c2c2c2c-2c2c-4c2c-8c2c-2c2c2c2c2c2c' }),
        recordIn('captured', { clipId: '3d3d3d3d-3d3d-4d3d-8d3d-3d3d3d3d3d3d' }),
      ]),
      3,
    );
  });

  test('a row sent from the question says Saving… until it ends, then Saved in place until the panel closes (Q12)', async () => {
    const { deps, store, helper } = makeDeps();
    await store.put(recordIn('waiting, no destination'));
    helper.behave = { hello: (m) => (m.workspace_id ? READY_FOR(m) : READY), commit: (m) => SAVED(m.clip_id) };
    const { session, drawn, last } = openPanel(deps);
    await session.open();
    const from = drawn.length;
    await session.answer({ question: last().question.id, choice: 'save' });
    const since = drawn.slice(from);
    // The question leaves at once; it is never drawn again for a page being sent.
    assert.equal(since[0].question, null);
    assert.equal(since[0].rows[0].line, 'Web clips in Reading · Saving…');
    assert.ok(since.every((m) => m.question === null));
    assert.equal(last().rows[0].line, 'Web clips in Reading · Saved');
    await session.close();
    assert.equal((await store.get(CLIP)).unseen, undefined);
  });
});
