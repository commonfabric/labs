/** Structured-clone storage for row credentials and per-tab CRAB queues. */

const fallback = new WeakMap<object, Map<string, unknown>>();

/** Records to write by key. An `undefined` value removes the record. */
export type RecordChanges = Iterable<readonly [key: string, value: unknown]>;

/** Applies all changes while the transaction still owns the records it read. */
function transact(
  scope: object,
  keys: readonly string[],
  change?: (values: unknown[]) => RecordChanges,
): Promise<unknown[]> {
  if (typeof indexedDB === "undefined" && typeof document === "undefined") {
    let records = fallback.get(scope);
    if (!records) fallback.set(scope, records = new Map());
    const values = keys.map((key) => structuredClone(records.get(key)));
    for (const [key, next] of change?.(values) ?? []) {
      if (next === undefined) records.delete(key);
      else records.set(key, structuredClone(next));
    }
    return Promise.resolve(values);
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
        const requests = keys.map((key) => store.get(key));
        const values = () => requests.map((request) => request.result);
        tx.onabort = () =>
          reject(tx.error ?? new Error("Record transaction aborted"));
        tx.oncomplete = () => resolve(values());
        const last = requests.at(-1);
        if (change && last) {
          // Requests of one transaction complete in order.
          last.onsuccess = () => {
            try {
              for (const [key, next] of change(values())) {
                if (next === undefined) store.delete(key);
                else store.put(next, key);
              }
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
  const update = async (key: string, change: (value: unknown) => unknown) =>
    (await transact(scope, [key], ([value]) => [[key, change(value)]]))[0];
  return {
    read: async (key: string) => (await transact(scope, [key]))[0],
    write: (key: string, value: unknown) => update(key, () => value),
    update,

    /** Reads the records of `keys`, at least one, and applies any changes. */
    transaction: (
      keys: readonly string[],
      change?: (values: unknown[]) => RecordChanges,
    ) => transact(scope, keys, change),
  };
}

/** IndexedDB returns owned buffers for binary row records. */
export function recordBytes(value: unknown): value is Uint8Array<ArrayBuffer> {
  return value instanceof Uint8Array && value.buffer instanceof ArrayBuffer;
}
