// SPDX-License-Identifier: MPL-2.0

// The records' store in the extension: one IndexedDB database in the
// background, one record per save (TECHNICAL §7). The port is in store.mjs.

const DATABASE = 'koru-web-clip';
// 2 (Increment 10): an index on `state`, so the background can find the
// unsettled and withdrawn records without reading every kept page. Records
// are unchanged by the upgrade; a database of version 1 gains the index over
// the records it already holds.
const VERSION = 2;
const RECORDS = 'records';
const BY_STATE = 'state';

function request(req) {
  return new Promise((resolve, reject) => {
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

function open(indexedDB) {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DATABASE, VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      const records = db.objectStoreNames.contains(RECORDS)
        ? req.transaction.objectStore(RECORDS)
        : db.createObjectStore(RECORDS, { keyPath: 'clip_id' });
      if (!records.indexNames.contains(BY_STATE)) records.createIndex(BY_STATE, 'state');
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

export class IndexedDbStore {
  constructor(indexedDB = globalThis.indexedDB) {
    this.indexedDB = indexedDB;
    this.db = null;
  }

  async database() {
    if (!this.db) {
      this.db = await open(this.indexedDB);
      // Another version of the extension asked for the database: let it go.
      this.db.onversionchange = () => {
        this.db.close();
        this.db = null;
      };
    }
    return this.db;
  }

  /** Runs `work` in one transaction and resolves when it has committed. */
  async transact(mode, work) {
    const db = await this.database();
    return new Promise((resolve, reject) => {
      // A strict transaction resolves only once the write is on disk.
      const tx = db.transaction(RECORDS, mode, { durability: 'strict' });
      let result;
      tx.oncomplete = () => resolve(result);
      tx.onerror = () => reject(tx.error);
      tx.onabort = () => reject(tx.error ?? new Error('transaction aborted'));
      request(work(tx.objectStore(RECORDS))).then((value) => {
        result = value;
      }, reject);
    });
  }

  get(clipId) {
    return this.transact('readonly', (records) => records.get(clipId));
  }

  async put(record) {
    await this.transact('readwrite', (records) => records.put(record));
  }

  async delete(clipId) {
    await this.transact('readwrite', (records) => records.delete(clipId));
  }

  list() {
    return this.transact('readonly', (records) => records.getAll());
  }

  /** The records in `states`, read through the index: no other record is read. */
  async byState(states) {
    const db = await this.database();
    return new Promise((resolve, reject) => {
      const tx = db.transaction(RECORDS, 'readonly');
      const index = tx.objectStore(RECORDS).index(BY_STATE);
      const found = [];
      for (const state of states) {
        request(index.getAll(state)).then((records) => found.push(...records), reject);
      }
      tx.oncomplete = () => resolve(found);
      tx.onerror = () => reject(tx.error);
      tx.onabort = () => reject(tx.error ?? new Error('transaction aborted'));
    });
  }
}
