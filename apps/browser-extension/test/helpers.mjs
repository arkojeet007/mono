// SPDX-License-Identifier: MPL-2.0

// What the extension's tests share: the contract's vectors, the English
// messages read the way the browser reads them, and fakes for the port, the
// page and the clock. Not a test file itself (the test files end .test.mjs).

import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const EXTENSION = join(dirname(fileURLToPath(import.meta.url)), '..');
export const ROOT = join(EXTENSION, '..', '..');
const VECTORS = join(ROOT, 'contracts', 'vectors', 'web-clip-v1');

export function vectors(name) {
  return JSON.parse(readFileSync(join(VECTORS, `${name}.json`), 'utf8'));
}

export function messagesFile() {
  return JSON.parse(readFileSync(join(EXTENSION, '_locales', 'en', 'messages.json'), 'utf8'));
}

/**
 * chrome.i18n.getMessage over the English file: `$NAME$` placeholders take
 * their `$n` content from the substitutions; a missing key is "".
 */
export function englishGetMessage() {
  const messages = messagesFile();
  return (key, substitutions = []) => {
    const entry = messages[key];
    if (!entry) return '';
    const subs = Array.isArray(substitutions) ? substitutions : [substitutions];
    const placeholders = Object.fromEntries(
      Object.entries(entry.placeholders ?? {}).map(([name, p]) => [name.toLowerCase(), p.content]),
    );
    return entry.message.replace(/\$([A-Za-z0-9_@]+)\$/g, (_, name) => {
      const content = placeholders[name.toLowerCase()] ?? '';
      return content.replace(/\$(\d)/g, (__, n) => String(subs[Number(n) - 1] ?? ''));
    });
  };
}

/** A clock the test moves by hand. */
export function fakeClock(start = 1_798_675_200_000) {
  let now = start;
  let steady = 0;
  const timers = new Map();
  let nextId = 1;
  return {
    now: () => now,
    steady: () => steady,
    setTimeout(fn, ms) {
      const id = nextId++;
      timers.set(id, { at: steady + ms, fn });
      return id;
    },
    clearTimeout(id) {
      timers.delete(id);
    },
    advance(ms) {
      now += ms;
      steady += ms;
      for (const [id, timer] of [...timers]) {
        if (timer.at <= steady) {
          timers.delete(id);
          timer.fn();
        }
      }
    },
    pending: () => timers.size,
  };
}

/**
 * A port to a scripted helper. `script(message, port)` is called with each
 * message the extension sends, and answers with `port.reply(m)` or
 * `port.drop(errorText)`. Every send is recorded with the store's writes as
 * they were at that moment, so a test can say what was on disk before it.
 */
export function fakeHelper(script, store) {
  const sent = [];
  let port;
  const connect = () => {
    const listeners = { message: [], disconnect: [] };
    let open = true;
    port = {
      open: () => open,
      reply(message) {
        queueMicrotask(() => {
          if (open) for (const l of listeners.message) l(structuredClone(message));
        });
      },
      drop(errorText = 'Native host has exited.') {
        queueMicrotask(() => {
          if (!open) return;
          open = false;
          for (const l of listeners.disconnect) l(errorText);
        });
      },
    };
    return {
      postMessage(message) {
        if (!open) throw new Error('Attempting to use a disconnected port object');
        sent.push({ message: structuredClone(message), writes: store ? store.writes.length : 0 });
        script(message, port);
      },
      onMessage: (l) => listeners.message.push(l),
      onDisconnect: (l) => listeners.disconnect.push(l),
      disconnect() {
        open = false;
      },
    };
  };
  return { connect, sent, port: () => port };
}

/** A page that shows views and gives a reading. */
export function fakePage(reading, { scriptable = true, store } = {}) {
  const shown = [];
  /** How many store writes there were when each view was shown. */
  const writesWhenShown = [];
  return {
    shown,
    writesWhenShown,
    hidden: 0,
    async show(tabId, view) {
      if (!scriptable) throw new Error('Cannot access contents of the page');
      shown.push(view);
      writesWhenShown.push(store ? store.writes.length : 0);
    },
    async hide() {
      if (!scriptable) throw new Error('Cannot access contents of the page');
      this.hidden += 1;
    },
    async capture() {
      if (reading instanceof Error) throw reading;
      return structuredClone(reading);
    },
  };
}

/** An article reading of `words` words with `pictures` pictures. */
export function articleReading({ words = 400, pictures = 0, stillLoading = false } = {}) {
  const text = Array.from({ length: words }, (_, i) => `word${i}`).join(' ');
  const images = Array.from({ length: pictures }, (_, index) => ({
    index,
    url: `https://example.org/${index}.png`,
    loaded: true,
  }));
  const markdown = `# A headline\n\n${text}\n\n${images
    .map((i) => `![picture ${i.index}](koru-clip:${i.index})`)
    .join('\n\n')}\n`;
  return {
    url: 'https://example.org/a/b',
    title: 'A headline - Example',
    lang: 'en',
    dir: '',
    still_loading: stillLoading,
    article: {
      title: 'A headline',
      site_name: 'Example',
      author: 'A. Writer',
      published: '2026-12-30',
      lang: 'en',
      dir: 'ltr',
      text,
      markdown,
      images,
    },
  };
}
