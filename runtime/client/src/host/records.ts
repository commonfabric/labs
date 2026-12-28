/** Structured-clone storage for row credentials and per-tab CRAB queues. */

const fallback = new WeakMap<object, Map<string, unknown>>();

/** The keys of one transaction, at least one. */
type Keys = readonly [string, ...string[]];

/** Replaces the values of some keys by the ones it returns, in the same order. */
type Change = (values: unknown[]) => readonly unknown[];

/**
 * Reads `keys` and applies a single change while the transaction still owns
 * their records. Either every record changes or none does.
 */
function transact(
  scope: object,
  keys: Keys,
  change?: Change,
): Promise<unknown[]> {
  if (typeof indexedDB === "undefined" && typeof document === "undefined") {
    let records = fallback.get(scope);
    if (!records) fallback.set(scope, records = new Map());
    const values = keys.map((key) => structuredClone(records.get(key)));
    if (change) {
      const next = change(values).map((value) => structuredClone(value));
      keys.forEach((key, i) => {
        if (next[i] === undefined) records.delete(key);
        else records.set(key, next[i]);
      });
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
        const values = () => requests.map(({ result }) => result);
        tx.onabort = () =>
          reject(tx.error ?? new Error("Record transaction aborted"));
        tx.oncomplete = () => resolve(values());
        if (change) {
          // Requests succeed in the order in which they were made.
          requests.at(-1)!.onsuccess = () => {
            try {
              const next = change(values());
              keys.forEach((key, i) => {
                if (next[i] === undefined) store.delete(key);
                else store.put(next[i], key);
              });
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
    (await transact(scope, [key], ([value]) => [change(value)]))[0];
  return {
    read: async (key: string) => (await transact(scope, [key]))[0],
    write: (key: string, value: unknown) => update(key, () => value),
    update,

    /** Reads several keys at one point in time. */
    readAll: (keys: Keys) => transact(scope, keys),

    /** Changes several keys in one step, or none of them. */
    updateAll: async (keys: Keys, change: Change) =>
      await transact(scope, keys, change),
  };
}

/** IndexedDB returns owned buffers for binary row records. */
export function recordBytes(value: unknown): value is Uint8Array<ArrayBuffer> {
  return value instanceof Uint8Array && value.buffer instanceof ArrayBuffer;
}
