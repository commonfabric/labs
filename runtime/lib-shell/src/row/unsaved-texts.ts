/** Keeps typed text in the tab until a page of its space has saved it. */

import type { KeptText, UnsavedTexts } from "@commonfabric/client";

/** The key of the item with the texts of the whole tab, in format 1. */
const item = "cf.row.unsaved.1";

/** The most characters that the tab keeps, of about 5 million in a browser. */
const maxCharacters = 2 ** 20;

/**
 * How long the tab keeps a text that no page has shown or sent. A server takes
 * a text for one day. After that the next page only shows it.
 */
const keptMs = 7 * 86_400_000;

/** The texts that hosts of this document are sending. */
const sending = new Set<string>();

/** Hosts in this document that can take over a released edit. */
const waiting = new Set<() => void>();

type TabStorage = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** The texts of the tab, each with the person who typed it. */
type Entries = Record<string, { owner: string; text: KeptText }>;

/** Stores versions as decimal strings, which JSON can hold. */
const encode = (_: string, value: unknown) =>
  typeof value === "bigint" ? String(value) : value;

/** A decimal version or history, as written by `encode`. */
function decimal(value: unknown): boolean {
  return typeof value === "string" && /^\d{1,20}$/.test(value);
}

/** Returns the tab's storage, which a browser can deny to a page. */
function tabStorage(): TabStorage | undefined {
  let storage: TabStorage | undefined;
  try {
    storage = sessionStorage;
  } catch {
    // The page then keeps no text after it has gone.
  }
  return storage;
}

/**
 * Returns the texts that `principal` typed in this tab on the deployment
 * `identity`. They end with the tab. Returns nothing without a storage.
 */
export function unsavedTexts(
  identity: string,
  principal: string,
  storage: TabStorage | undefined = tabStorage(),
  now: () => number = Date.now,
): UnsavedTexts & { readonly waiting: boolean } | undefined {
  if (!storage) return;
  const owner = [identity, principal].join(".");

  function read(): Entries {
    let entries: Entries | undefined;
    try {
      entries = JSON.parse(storage!.getItem(item) ?? "{}");
    } catch {
      // Something else has written the item, and it holds no text.
    }
    const oldest = now() - keptMs;
    return Object.fromEntries(
      Object.entries(entries ?? {}).filter(([, entry]) =>
        typeof entry?.owner === "string" &&
        Number.isFinite(entry.text?.typedAtMs) &&
        entry.text.typedAtMs > oldest &&
        typeof entry.text.place?.space === "string" &&
        typeof entry.text.place.instance === "string" &&
        typeof entry.text.place.planHash === "string" &&
        Array.isArray(entry.text.place.path) &&
        decimal(entry.text.generation) && decimal(entry.text.typed?.version) &&
        Array.isArray(entry.text.typed.waiting) &&
        typeof entry.text.typed.next === "string" &&
        (!entry.text.typed.sent ||
          (typeof entry.text.typed.sent.id === "string" &&
            Array.isArray(entry.text.typed.sent.changes)))
      ),
    );
  }

  /** Returns whether the tab has room for the texts. */
  function write(entries: Entries): boolean {
    const text = JSON.stringify(entries, encode);
    if (text.length > maxCharacters) return false;
    try {
      if (text === "{}") storage!.removeItem(item);
      else storage!.setItem(item, text);
    } catch {
      return false;
    }
    return true;
  }

  // Removes the texts that are too old, of every person.
  try {
    if (storage.getItem(item) !== null) write(read());
  } catch {
    return;
  }

  return {
    keep(key, text) {
      const { [key]: previous, ...others } = read();
      if (!text) {
        sending.delete(key);
        return write(others);
      }
      if (!write({ ...others, [key]: { owner, text } })) {
        // An older version would restore text that the person has replaced.
        if (previous) write(others);
        return false;
      }
      sending.add(key);
      return true;
    },
    release(key) {
      if (!sending.delete(key)) return;
      queueMicrotask(() => {
        for (const resume of waiting) resume();
      });
    },
    onRelease(resume) {
      waiting.add(resume);
      return () => waiting.delete(resume);
    },
    /** Whether a text waits for a page of its space. */
    get waiting() {
      return Object.values(read()).some((entry) => entry.owner === owner);
    },
    take(space, instance) {
      return Object.entries(read()).filter(([key, entry]) =>
        entry.owner === owner && entry.text.place.space === space &&
        (!entry.text.place.path.length ||
          entry.text.place.instance === instance) &&
        !sending.has(key)
      ).map(([key, { text }]) => {
        sending.add(key);
        const { typed } = text;
        const [version, generation] = [typed.version, text.generation].map(
          BigInt,
        );
        return [key, { ...text, generation, typed: { ...typed, version } }];
      });
    },
  };
}
