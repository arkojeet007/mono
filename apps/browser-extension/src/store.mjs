// SPDX-License-Identifier: MPL-2.0

// The records' storage, behind a port. The extension uses the IndexedDB one
// (store-idb.mjs); Node's tests use the one in memory below.
//
// A store holds one record per save, by `clip_id`:
//
//   get(clipId)    -> Promise<record | undefined>
//   put(record)    -> Promise<void>   (resolves once the write is durable)
//   delete(clipId) -> Promise<void>
//   list()         -> Promise<record[]>
//   byState(states) -> Promise<record[]>  (only the records in those states)
//
// Records are plain data. A store hands out copies, so nothing the caller does
// to a record changes what was written.

export class MemoryStore {
  constructor() {
    this.records = new Map();
    /** Every write, in order, as written: what a test reads to check the order. */
    this.writes = [];
  }

  async get(clipId) {
    const record = this.records.get(clipId);
    return record === undefined ? undefined : structuredClone(record);
  }

  async put(record) {
    const copy = structuredClone(record);
    this.records.set(copy.clip_id, copy);
    this.writes.push(structuredClone(copy));
  }

  async delete(clipId) {
    this.records.delete(clipId);
    this.writes.push({ deleted: clipId });
  }

  async list() {
    return [...this.records.values()].map((record) => structuredClone(record));
  }

  async byState(states) {
    const wanted = new Set(states);
    return [...this.records.values()]
      .filter((record) => wanted.has(record.state))
      .map((record) => structuredClone(record));
  }
}
