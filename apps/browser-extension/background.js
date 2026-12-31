// SPDX-License-Identifier: MPL-2.0

// The extension's background (a module service worker). It owns the browser's
// side of a save: the click or the shortcut, the records, the port to Koru's
// helper `koru-clip`, and the scripts it puts into the page. The save itself is
// src/save.mjs; this file only hands it the browser.

import { act } from './src/act.mjs';
import { isClipId } from './src/messages.mjs';
import { markFor, PanelSession } from './src/panel.mjs';
import { IndexedDbStore } from './src/store-idb.mjs';
import {
  cancelFor,
  onAlarm,
  recover,
  saveAndSettle,
  tryAgain,
  tryEachUnsettled,
} from './src/unsettled.mjs';
import { makeWords } from './src/words.mjs';

/** The helper's native-messaging name (TECHNICAL §10). */
const HOST = 'do.koru.clip';
const COMMAND = 'save-page';
const LIBRARIES = ['lib/Readability.js', 'lib/turndown.js', 'lib/turndown-plugin-gfm.js'];

const PANEL = 'panel/panel.html';
const MENU_RECENT = 'koru-recent-saves';

/**
 * The records' store, telling the background of every change: the mark and
 * an open panel are drawn again from the records.
 */
const store = (() => {
  const inner = new IndexedDbStore();
  return {
    get: (clipId) => inner.get(clipId),
    list: () => inner.list(),
    byState: (states) => inner.byState(states),
    async put(record) {
      await inner.put(record);
      changed();
    },
    async delete(clipId) {
      await inner.delete(clipId);
      changed();
    },
  };
})();

const words = makeWords((key, substitutions) => chrome.i18n.getMessage(key, substitutions), {
  locale: chrome.i18n.getUILanguage(),
  dir: chrome.i18n.getMessage('@@bidi_dir') === 'rtl' ? 'rtl' : 'ltr',
});

function browserName() {
  const brands = globalThis.navigator?.userAgentData?.brands ?? [];
  return brands.some((b) => /edge/i.test(b.brand)) ? 'edge' : 'chrome';
}

/** Ids, codes, counts and times only: never an address, a title or page content. */
function log(event, fields) {
  console.warn('[koru-clip]', event, JSON.stringify(fields));
}

function connect() {
  const port = chrome.runtime.connectNative(HOST);
  return {
    postMessage: (message) => port.postMessage(message),
    onMessage: (listener) => port.onMessage.addListener(listener),
    onDisconnect: (listener) =>
      port.onDisconnect.addListener(() => listener(chrome.runtime.lastError?.message ?? '')),
    disconnect: () => port.disconnect(),
  };
}

async function run(tabId, injection) {
  const [frame] = await chrome.scripting.executeScript({ target: { tabId }, ...injection });
  return frame?.result;
}

const page = {
  /** Draws a view in the page's confirmation. Rejects when the page cannot be scripted. */
  async show(tabId, view) {
    await run(tabId, { files: ['page/confirmation.js'] });
    await run(tabId, {
      func: (v) => {
        /* global koruConfirmation */
        koruConfirmation.show(v);
      },
      args: [view],
    });
  },

  /** Takes the confirmation off the page, if it is there. */
  async hide(tabId) {
    await run(tabId, {
      func: () => {
        /* global koruConfirmation */
        if (typeof koruConfirmation !== 'undefined') koruConfirmation.hide();
      },
    });
  },

  /** The page script's reading of the page (page/capture.js). */
  async capture(tabId) {
    const present = await run(tabId, {
      func: () =>
        typeof Readability === 'function' &&
        typeof TurndownService === 'function' &&
        typeof turndownPluginGfm === 'object',
    });
    if (present !== true) await run(tabId, { files: LIBRARIES });
    const reading = await run(tabId, { files: ['page/capture.js'] });
    if (!reading || typeof reading !== 'object') throw new Error('the page script gave nothing');
    return reading;
  },
};

const deps = {
  store,
  page,
  connect,
  clock: {
    now: () => Date.now(),
    steady: () => performance.now(),
    setTimeout: (fn, ms) => setTimeout(fn, ms),
    clearTimeout: (id) => clearTimeout(id),
  },
  alarms: {
    create: (name, when) => chrome.alarms.create(name, { when }),
    clear: (name) => chrome.alarms.clear(name),
  },
  uuid: () => crypto.randomUUID(),
  words,
  identity: { extensionVersion: chrome.runtime.getManifest().version, browser: browserName() },
  locale: chrome.i18n.getUILanguage(),
  log,
};

/** Pages whose address says the browser lets an extension read them. */
function mayRead(url) {
  return typeof url === 'string' && /^(https?|file):/i.test(url);
}

function save(tab) {
  if (!tab || tab.id === undefined) return;
  if (!mayRead(tab.url)) {
    // The Koru panel says so, from a later increment. Nothing is recorded.
    log('not_scriptable', { tab: tab.id });
    return;
  }
  saveAndSettle(deps, { id: tab.id, url: tab.url, title: tab.title }).catch((error) => {
    log('save_failed', { name: error?.name ?? 'Error' });
  });
}

// --- The mark on the button (design/Button.dc.html) ---------------------

/** The Koru button, drawn from the design's paths, with or without the needs-you mark. */
function drawButton(size, needsYou) {
  const canvas = new OffscreenCanvas(size, size);
  const ctx = canvas.getContext('2d');
  ctx.scale(size / 20, size / 20);
  ctx.fillStyle = '#191919';
  ctx.beginPath();
  ctx.roundRect(0, 0, 20, 20, 5);
  ctx.fill();
  ctx.strokeStyle = '#FFFFFF';
  ctx.lineWidth = 1.8;
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  ctx.stroke(new Path2D('M7 5v10M13.2 5L7 10.2l6.2 4.8'));
  if (needsYou) {
    // The filled square, in the corner: it differs from the waiting ring in
    // shape, not only in color.
    ctx.translate(8, 8);
    ctx.scale(12 / 22, 12 / 22);
    ctx.beginPath();
    ctx.roundRect(1, 1, 20, 20, 5);
    ctx.fillStyle = '#8A5A1E';
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.stroke();
    ctx.lineWidth = 2.4;
    ctx.stroke(new Path2D('M11 6v6'));
    ctx.beginPath();
    ctx.arc(11, 15.6, 1.4, 0, Math.PI * 2);
    ctx.fillStyle = '#FFFFFF';
    ctx.fill();
  }
  return ctx.getImageData(0, 0, size, size);
}

/**
 * Sets the mark, its words and the popup from the records. While the mark is
 * on, a click opens the panel and saves nothing (TECHNICAL §9).
 */
async function applyMark() {
  const mark = await markFor(deps);
  const on = mark.needsYou > 0;
  await chrome.action.setIcon({ imageData: { 16: drawButton(16, on), 32: drawButton(32, on) } });
  await chrome.action.setTitle({ title: mark.title });
  await chrome.action.setPopup({ popup: on ? `${PANEL}?from=mark` : '' });
  return mark;
}

// --- The Koru panel -------------------------------------------------------

let session = null;
let redraw = null;

/** A record changed: the mark, and an open panel, are drawn again once. */
function changed() {
  if (redraw) return;
  redraw = setTimeout(() => {
    redraw = null;
    applyMark().catch((error) => log('mark_failed', { name: error?.name ?? 'Error' }));
    session?.refresh().catch((error) => log('panel_failed', { name: error?.name ?? 'Error' }));
  }, 0);
}

chrome.runtime.onConnect.addListener((port) => {
  // The confirmation holds this port while it says Saving…, so that it can
  // close if this background stops (page/confirmation.js). Nothing is sent on it.
  if (port.name === 'koru-confirmation') return;
  if (port.name !== 'koru-panel' || port.sender?.id !== chrome.runtime.id) return;
  const mine = new PanelSession(deps, (message) => {
    try {
      port.postMessage(message);
    } catch {
      // Closed meanwhile.
    }
  });
  session = mine;
  mine.open().catch((error) => log('panel_failed', { name: error?.name ?? 'Error' }));
  port.onMessage.addListener((message) => {
    if (message?.type === 'press' && isClipId(message.clip_id)) {
      mine.press(message).catch((error) => log('panel_failed', { name: error?.name ?? 'Error' }));
    } else if (message?.type === 'answer') {
      // The person answered the question on screen (panel use 2, D14).
      mine
        .answer({ question: message.question, choice: message.choice })
        .catch((error) => log('panel_failed', { name: error?.name ?? 'Error' }));
    } else if (message?.type === 'save-front') {
      chrome.tabs
        .query({ active: true, lastFocusedWindow: true })
        .then(([tab]) => save(tab))
        .catch(() => {});
    }
  });
  port.onDisconnect.addListener(() => {
    if (session === mine) session = null;
    mine.close().catch((error) => log('panel_failed', { name: error?.name ?? 'Error' }));
  });
});

/** *Recent saves*, from the button's own menu: the panel, whatever the mark. */
async function openPanel() {
  await chrome.action.setPopup({ popup: PANEL });
  try {
    await chrome.action.openPopup();
  } finally {
    await applyMark();
  }
}

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: MENU_RECENT,
      title: chrome.i18n.getMessage('recent_saves'),
      contexts: ['action'],
    });
  });
});
chrome.contextMenus.onClicked.addListener((info) => {
  if (info.menuItemId === MENU_RECENT) {
    openPanel().catch((error) => log('panel_failed', { name: error?.name ?? 'Error' }));
  }
});

/**
 * Open in Koru, Undo or Cancel, pressed on the confirmation
 * (page/confirmation.js). Only this extension's own script in a tab can send
 * it, and only with a clip id: the record says the rest.
 */
function onAction(message, sender) {
  if (sender.id !== chrome.runtime.id || !sender.tab || sender.tab.id === undefined) return;
  // `koru-clip-stopped`, from a confirmation whose background stopped while it
  // said Saving…, needs no answer: it has started this background, whose
  // `recover` (below) has already found the page.
  if (message?.type === 'koru-clip-stopped') return;
  if (message?.type !== 'koru-clip-action' || !isClipId(message.clip_id)) return;
  const tabId = sender.tab.id;
  if (message.action === 'cancel') {
    cancelFor(deps, { clipId: message.clip_id, tabId }).catch((error) =>
      log('cancel_failed', { name: error?.name ?? 'Error' }),
    );
    return;
  }
  if (message.action === 'retry') {
    tryAgain(deps, message.clip_id, { tabId })
      .then((result) => {
        // A page with no destination: the confirmation has closed, and the
        // panel names the workspace and asks (D14, TECHNICAL §8). If the
        // browser will not open it now, the needs-you mark leads to it.
        if (result.outcome === 'ask') return openPanel();
        return null;
      })
      .catch((error) => log('retry_failed', { name: error?.name ?? 'Error' }));
    return;
  }
  if (message.action !== 'open' && message.action !== 'undo') return;
  act(deps, { clipId: message.clip_id, purpose: message.action, tabId }).catch((error) =>
    log('act_failed', { name: error?.name ?? 'Error' }),
  );
}

chrome.action.onClicked.addListener(save);
// A later try, set before this background may have been stopped (D18).
chrome.alarms.onAlarm.addListener((alarm) => {
  onAlarm(deps, alarm.name)?.catch((error) => log('retry_failed', { name: error?.name ?? 'Error' }));
});
// The browser has started: each save Koru may have is tried (D18).
chrome.runtime.onStartup.addListener(() => {
  tryEachUnsettled(deps).catch((error) => log('retry_failed', { name: error?.name ?? 'Error' }));
});
// This background has started: a save left mid-send by the last one is
// unconfirmed now, and the mark is set from the records.
recover(deps).catch((error) => log('recover_failed', { name: error?.name ?? 'Error' }));
changed();
chrome.runtime.onMessage.addListener(onAction);
chrome.commands.onCommand.addListener((command, tab) => {
  if (command === COMMAND) save(tab);
});
