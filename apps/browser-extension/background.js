// SPDX-License-Identifier: MPL-2.0

// The extension's background (a module service worker). It owns the browser's
// side of a save: the click or the shortcut, the records, the port to Koru's
// helper `koru-clip`, and the scripts it puts into the page. The save itself is
// src/save.mjs; this file only hands it the browser.

import { act } from './src/act.mjs';
import { isClipId } from './src/messages.mjs';
import { cancelSave, saveTab } from './src/save.mjs';
import { IndexedDbStore } from './src/store-idb.mjs';
import { makeWords } from './src/words.mjs';

/** The helper's native-messaging name (TECHNICAL §10). */
const HOST = 'do.koru.clip';
const COMMAND = 'save-page';
const LIBRARIES = ['lib/Readability.js', 'lib/turndown.js', 'lib/turndown-plugin-gfm.js'];

const store = new IndexedDbStore();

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
  saveTab(deps, { id: tab.id, url: tab.url, title: tab.title }).catch((error) => {
    log('save_failed', { name: error?.name ?? 'Error' });
  });
}

/**
 * Open in Koru, Undo or Cancel, pressed on the confirmation
 * (page/confirmation.js). Only this extension's own script in a tab can send
 * it, and only with a clip id: the record says the rest.
 */
function onAction(message, sender) {
  if (sender.id !== chrome.runtime.id || !sender.tab || sender.tab.id === undefined) return;
  if (message?.type !== 'koru-clip-action' || !isClipId(message.clip_id)) return;
  const tabId = sender.tab.id;
  if (message.action === 'cancel') {
    cancelSave(deps, { clipId: message.clip_id, tabId }).catch((error) =>
      log('cancel_failed', { name: error?.name ?? 'Error' }),
    );
    return;
  }
  if (message.action !== 'open' && message.action !== 'undo') return;
  act(deps, { clipId: message.clip_id, purpose: message.action, tabId }).catch((error) =>
    log('act_failed', { name: error?.name ?? 'Error' }),
  );
}

chrome.action.onClicked.addListener(save);
chrome.runtime.onMessage.addListener(onAction);
chrome.commands.onCommand.addListener((command, tab) => {
  if (command === COMMAND) save(tab);
});
