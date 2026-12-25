/** Structured-clone storage for row credentials and per-tab CRAB queues. */

const fallback = new WeakMap<object, Map<string, unknown>>();

/** The keys of one transaction, at least one. */
type Keys = readonly [string, ...string[]];

/** Replaces the values of some keys by the ones it returns, in the same order. */
type Change = (values: unknown[]) => readonly unknown[];

/** Records to write by key. An `undefined` value removes the record. */
export type RecordChanges = Iterable<readonly [key: string, value: unknown]>;

/**
 * Reads `keys` and applies all changes while the transaction still owns the
 * records. Either every record changes or none does.
 */
function transact(
  scope: object,
  keys: Keys,
  change?: (values: unknown[]) => RecordChanges,
): Promise<unknown[]> {
  if (typeof indexedDB === "undefined" && typeof document === "undefined") {
    let records = fallback.get(scope);
    if (!records) fallback.set(scope, records = new Map());
    const values = keys.map((key) => structuredClone(records.get(key)));
    if (change) {
      const changes = [...change(values)].map(([key, value]) =>
        [key, structuredClone(value)] as const
      );
      for (const [key, value] of changes) {
        if (value === undefined) records.delete(key);
        else records.set(key, value);
      }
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
              for (const [key, value] of change(values())) {
                if (value === undefined) store.delete(key);
                else store.put(value, key);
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

    /** Reads several keys at one point in time. */
    readAll: (keys: Keys) => transact(scope, keys),

    /** Changes several keys in one step, or none of them. */
    updateAll: async (keys: Keys, change: Change) =>
      await transact(scope, keys, (values) => {
        const next = change(values);
        return keys.map((key, i) => [key, next[i]] as const);
      }),

    /**
     * As `updateAll()`, for a change that names its records itself. It can
     * also change records that the transaction did not read.
     */
    transaction: async (
      keys: Keys,
      change: (values: unknown[]) => RecordChanges,
    ) => await transact(scope, keys, change),
  };
}

/** IndexedDB returns owned buffers for binary row records. */
export function recordBytes(value: unknown): value is Uint8Array<ArrayBuffer> {
  return value instanceof Uint8Array && value.buffer instanceof ArrayBuffer;
}
