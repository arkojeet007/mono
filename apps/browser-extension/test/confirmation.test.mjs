// SPDX-License-Identifier: MPL-2.0

// The confirmation's port to its background (page/confirmation.js): held
// while it says Saving…, and the confirmation closes if the port drops then;
// a settled view lets the port go, and a later drop changes nothing.
// The page script runs as it does in a tab, in a context of its own, over a
// small stand-in for the page's document.

import { test, describe } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import { fakeClock } from './helpers.mjs';

const SOURCE = readFileSync(new URL('../page/confirmation.js', import.meta.url), 'utf8');

/** Just enough of a document for the confirmation: elements, a tree, a shadow root. */
function fakeDocument() {
  class Node {
    constructor(name) {
      this.nodeName = name;
      this.children = [];
      this.parent = null;
      this.attributes = {};
      this.listeners = {};
      this.className = '';
      this.textContent = '';
      this.hidden = false;
    }
    get isConnected() {
      return this.root === true || (this.parent !== null && this.parent.isConnected);
    }
    appendChild(child) {
      if (child.parent) child.remove();
      child.parent = this;
      this.children.push(child);
      return child;
    }
    remove() {
      if (!this.parent) return;
      this.parent.children = this.parent.children.filter((c) => c !== this);
      this.parent = null;
    }
    replaceChildren(...nodes) {
      for (const c of this.children) c.parent = null;
      this.children = [];
      for (const n of nodes) this.appendChild(n);
    }
    setAttribute(k, v) {
      this.attributes[k] = String(v);
    }
    getAttribute(k) {
      return this.attributes[k] ?? null;
    }
    addEventListener(type, fn) {
      (this.listeners[type] ??= []).push(fn);
    }
    attachShadow() {
      const shadow = new Node('#shadow');
      shadow.parent = this;
      this.shadow = shadow;
      return shadow;
    }
    querySelectorAll(selector) {
      const out = [];
      const walk = (n) => {
        for (const c of n.children) {
          if (c.nodeName.toLowerCase() === selector) out.push(c);
          walk(c);
        }
      };
      walk(this);
      return out;
    }
    /** All the text under this node, shadow included. */
    text() {
      const own = this.textContent;
      const inner = [...this.children, ...(this.shadow ? [this.shadow] : [])].map((c) => c.text()).join(' ');
      return `${own} ${inner}`.replace(/\s+/g, ' ').trim();
    }
  }
  const documentElement = new Node('HTML');
  documentElement.root = true;
  return {
    documentElement,
    createElement: (name) => new Node(name.toUpperCase()),
    createElementNS: (ns, name) => new Node(name),
  };
}

/** A tab with the confirmation script in it, and the extension it talks to. */
function tab({ connectThrows = false } = {}) {
  const clock = fakeClock();
  const document = fakeDocument();
  const ports = [];
  const sent = [];
  const chrome = {
    runtime: {
      connect({ name }) {
        if (connectThrows) throw new Error('Extension context invalidated.');
        const listeners = [];
        const port = {
          name,
          closedByPage: false,
          onDisconnect: { addListener: (fn) => listeners.push(fn) },
          disconnect() {
            port.closedByPage = true;
          },
          /** The background stopped: the browser drops the port. */
          drop() {
            for (const fn of listeners) fn();
          },
        };
        ports.push(port);
        return port;
      },
      sendMessage(message) {
        // A copy: the page's objects come from a context of their own.
        sent.push(JSON.parse(JSON.stringify(message)));
        return Promise.resolve();
      },
    },
  };
  const context = vm.createContext({
    document,
    chrome,
    setTimeout: (fn, ms) => clock.setTimeout(fn, ms),
    clearTimeout: (id) => clock.clearTimeout(id),
    CSSStyleSheet: class {
      replaceSync() {}
    },
  });
  const inject = () => vm.runInContext(SOURCE, context);
  inject();
  const host = () => document.documentElement.children.find((c) => c.nodeName === 'KORU-CONFIRMATION');
  return {
    clock,
    ports,
    sent,
    inject,
    show: (view) => vm.runInContext(`koruConfirmation.show(${JSON.stringify(view)})`, context),
    hide: () => vm.runInContext('koruConfirmation.hide()', context),
    /** The confirmation's words, or null when it is not on the page. */
    shown: () => {
      clock.advance(60);
      const h = host();
      return h ? h.text() : null;
    },
  };
}

const view = (tone, title, extra = {}) => ({
  tone,
  title,
  reasons: [],
  detail: null,
  settled: true,
  lang: 'en',
  dir: 'ltr',
  ...extra,
});
const SAVING = view('progress', 'Saving…', { settled: false, clip_id: 'c1', actions: [{ action: 'cancel', label: 'Cancel' }] });
const SAVED = view('saved', 'Saved to Web clips', { detail: 'in Reading · 389 words', clip_id: 'c1', actions: [] });
const NOT_SAVED = view('not_saved', 'Not saved', { clip_id: 'c1', actions: [{ action: 'retry', label: 'Try again' }] });
const CANCELLING = view('progress', 'Cancelling…');

describe('the confirmation and the background doing the save', () => {
  test('Saving… holds one port; when it drops, the confirmation closes and a new background is started', () => {
    const t = tab();
    t.show(SAVING);
    assert.equal(t.shown(), 'Saving… Cancel');
    assert.equal(t.ports.length, 1);
    assert.equal(t.ports[0].name, 'koru-confirmation');
    // Drawn again (the script is injected with every view): still one port.
    t.inject();
    t.show(SAVING);
    assert.equal(t.ports.length, 1);

    t.ports[0].drop();
    assert.equal(t.shown(), null, 'closed');
    assert.deepEqual(t.sent, [{ type: 'koru-clip-stopped' }]);
    t.clock.advance(60_000);
    assert.deepEqual(t.sent, [{ type: 'koru-clip-stopped' }], 'said once');
  });

  for (const [name, settledView, words] of [
    ['Saved', SAVED, 'Saved to Web clips in Reading · 389 words'],
    ['Not saved', NOT_SAVED, 'Not saved Try again'],
    ['Cancelling…', CANCELLING, 'Cancelling…'],
  ]) {
    test(`a settled view (${name}) lets the port go, and a later drop does not close it`, () => {
      const t = tab();
      t.show(SAVING);
      t.show(settledView);
      assert.equal(t.ports[0].closedByPage, true, 'the page let it go');
      t.ports[0].drop();
      assert.equal(t.shown(), words, 'still on the page');
      assert.deepEqual(t.sent, []);
      // It goes away by itself, as a settled view does.
      t.clock.advance(6_000);
      assert.equal(t.shown(), null);
    });
  }

  test('a settled view shown first opens no port', () => {
    const t = tab();
    t.show(NOT_SAVED);
    t.show(SAVED);
    assert.equal(t.ports.length, 0);
  });

  test('taken off the page by the background, it lets the port go; a later drop starts nothing', () => {
    const t = tab();
    t.show(SAVING);
    t.hide();
    assert.equal(t.ports[0].closedByPage, true);
    t.ports[0].drop();
    assert.deepEqual(t.sent, []);
    assert.equal(t.shown(), null);
  });

  test('Saving… again after a settled view holds a new port, and only the new one counts', () => {
    const t = tab();
    t.show(SAVING);
    t.show(SAVED);
    t.show(SAVING);
    assert.equal(t.ports.length, 2);
    t.ports[0].drop();
    assert.equal(t.shown(), 'Saving… Cancel', 'the old port changes nothing');
    t.ports[1].drop();
    assert.equal(t.shown(), null);
    assert.equal(t.sent.length, 1);
  });

  test('with no extension to reach (updated or removed), Saving… is still drawn', () => {
    const t = tab({ connectThrows: true });
    t.show(SAVING);
    assert.equal(t.shown(), 'Saving… Cancel');
    t.show(SAVED);
    assert.equal(t.shown(), 'Saved to Web clips in Reading · 389 words');
  });
});
