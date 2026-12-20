/** Structured-clone storage for row credentials and per-tab CRAB queues. */

const fallback = new WeakMap<object, Map<string, unknown>>();

/** Applies a single change while the transaction still owns the record. */
function transact(
  scope: object,
  key: string,
  change?: (value: unknown) => unknown,
): Promise<unknown> {
  if (typeof indexedDB === "undefined" && typeof document === "undefined") {
    let records = fallback.get(scope);
    if (!records) fallback.set(scope, records = new Map());
    const value = structuredClone(records.get(key));
    if (change) {
      const next = change(value);
      if (next === undefined) records.delete(key);
      else records.set(key, structuredClone(next));
    }
    return Promise.resolve(value);
  }
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("cf.row");
    open.onupgradeneeded = () => open.result.createObjectStore("records");
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const db = open.result;
      try {
        const tx = db.transaction("records", change ? "readwrite" : "readonly");
        const store = tx.objectStore("records");
        const request = store.get(key);
        tx.onabort = () =>
          reject(tx.error ?? new Error("Record transaction aborted"));
        tx.oncomplete = () => resolve(request.result);
        if (change) {
          request.onsuccess = () => {
            try {
              const next = change(request.result);
              if (next === undefined) store.delete(key);
              else store.put(next, key);
            } catch (error) {
              tx.abort();
              reject(error);
            }
          };
        }
      } catch (error) {
        reject(error);
      } finally {
        db.close();
      }
    };
  });
}

/** Resolves writes only after commit. A missing IndexedDB scopes memory to the caller. */
export function binaryRecords(scope: object = globalThis) {
  return {
    read: (key: string) => transact(scope, key),
    write: (key: string, value: unknown) => transact(scope, key, () => value),
    update: (key: string, change: (value: unknown) => unknown) =>
      transact(scope, key, change),
  };
}

/** IndexedDB returns owned buffers for binary row records. */
export function recordBytes(value: unknown): value is Uint8Array<ArrayBuffer> {
  return value instanceof Uint8Array && value.buffer instanceof ArrayBuffer;
}
