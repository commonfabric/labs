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

type TabStorage = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** The texts of the tab, each with the person who typed it. */
type Entries = Record<string, { owner: string; text: KeptText }>;

/** Stores versions as decimal strings, which JSON can hold. */
const encode = (_: string, value: unknown) =>
  typeof value === "bigint" ? String(value) : value;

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
        entry?.text?.typedAtMs > oldest
      ),
    );
  }

  /** Returns whether the tab has room for the texts. */
  function write(entries: Entries): boolean {
    const text = JSON.stringify(entries, encode);
    if (text === "{}") storage!.removeItem(item);
    else if (text.length > maxCharacters) return false;
    else {
      try {
        storage!.setItem(item, text);
      } catch {
        return false;
      }
    }
    return true;
  }

  // Removes the texts that are too old, of every person.
  if (storage.getItem(item) !== null) write(read());

  return {
    keep(key, text) {
      const { [key]: _, ...others } = read();
      if (!text) {
        sending.delete(key);
        return write(others);
      }
      sending.add(key);
      return write({ ...others, [key]: { owner, text } });
    },
    release(key) {
      sending.delete(key);
    },
    /** Whether a text waits for a page of its space. */
    get waiting() {
      return Object.values(read()).some((entry) => entry.owner === owner);
    },
    take(space) {
      return Object.entries(read()).filter(([key, entry]) =>
        entry.owner === owner && entry.text.place.space === space &&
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
