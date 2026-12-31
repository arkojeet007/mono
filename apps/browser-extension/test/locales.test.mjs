// SPDX-License-Identifier: MPL-2.0

// Every word a person sees is in _locales/en, and every message there is used.

import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { test } from 'node:test';

import { EXTENSION, messagesFile } from './helpers.mjs';

/** The extension's own source: everything but the fetched libraries and the tests. */
function sources(dir = EXTENSION) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    const rel = relative(EXTENSION, path);
    if (entry.isDirectory()) {
      if (rel === 'lib' || rel === 'test' || rel === '_locales') continue;
      out.push(...sources(path));
    } else if (/\.(m?js|json)$/.test(entry.name)) {
      out.push(path);
    }
  }
  return out;
}

const PLURAL = ['one', 'other'];

function usedKeys() {
  const used = new Map();
  const add = (key, file) => used.set(key, relative(EXTENSION, file));
  for (const file of sources()) {
    const text = readFileSync(file, 'utf8');
    for (const [, key] of text.matchAll(/__MSG_([A-Za-z0-9_]+)__/g)) add(key, file);
    for (const [, key] of text.matchAll(/\bt\(\s*'([a-z0-9_]+)'/g)) add(key, file);
    for (const [, key] of text.matchAll(/getMessage\(\s*'([a-z0-9_]+)'/g)) add(key, file);
    for (const [, key] of text.matchAll(/\bcounted\(\s*'([a-z0-9_]+)'/g)) {
      for (const form of PLURAL) add(`${key}_${form}`, file);
    }
  }
  return used;
}

test('every message the extension asks for is in _locales/en', () => {
  const messages = messagesFile();
  const used = usedKeys();
  assert.ok(used.size > 10, 'the scan found the keys');
  for (const [key, file] of used) {
    assert.ok(Object.hasOwn(messages, key), `${key}, used in ${file}, is not in _locales/en`);
    assert.ok(messages[key].message, `${key} has words`);
  }
});

test('every message in _locales/en is used', () => {
  const used = usedKeys();
  for (const key of Object.keys(messagesFile())) {
    assert.ok(used.has(key), `${key} is in _locales/en and used nowhere`);
  }
});

test('the manifest names its words through _locales', () => {
  const manifest = JSON.parse(readFileSync(join(EXTENSION, 'manifest.json'), 'utf8'));
  assert.equal(manifest.default_locale, 'en');
  assert.match(manifest.name, /^__MSG_/);
  assert.match(manifest.description, /^__MSG_/);
  assert.match(manifest.action.default_title, /^__MSG_/);
  for (const command of Object.values(manifest.commands)) assert.match(command.description, /^__MSG_/);
});

test('the manifest asks for exactly the permissions of TECHNICAL §9', () => {
  const manifest = JSON.parse(readFileSync(join(EXTENSION, 'manifest.json'), 'utf8'));
  assert.deepEqual(manifest.permissions, [
    'activeTab',
    'scripting',
    'nativeMessaging',
    'storage',
    'unlimitedStorage',
    'contextMenus',
    'alarms',
  ]);
  assert.equal(manifest.host_permissions, undefined);
  assert.equal(manifest.content_scripts, undefined);
  assert.equal(manifest.action.default_popup, undefined);
  assert.equal(manifest.commands._execute_action, undefined);
});
