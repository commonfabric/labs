import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import type { KeptText } from "@commonfabric/client";

import { unsavedTexts } from "../src/row/unsaved-texts.ts";

const day = 86_400_000;

/** Returns the storage of one tab, and a clock that a test can move. */
function tab() {
  const items = new Map<string, string>();
  return {
    getItem: (name: string) => items.get(name) ?? null,
    setItem: (name: string, value: string) => void items.set(name, value),
    removeItem: (name: string) => void items.delete(name),
    items,
    now: day,
  };
}

/** Returns the texts of a person in one tab. */
const textsOf = (
  person: string,
  storage: ReturnType<typeof tab>,
  server = "server",
) => unsavedTexts(server, person, storage, () => storage.now)!;

/** Returns text that a person typed into an editor of `space`. */
function text(space: string, insert = "\u{1f600}\ud800"): KeptText {
  return {
    typed: {
      version: 2n ** 60n,
      length: 4,
      waiting: [{ from: 4, to: 4, insert }],
      next: "e1",
    },
    place: {
      space,
      instance: "a2",
      path: [],
      planHash: "a3",
      view: 1,
      template: 2,
    },
    hole: 3,
    generation: 2n ** 60n + 1n,
    typedAtMs: day,
  };
}

describe("unsavedTexts", () => {
  it("gives a later page the text of its space", () => {
    const storage = tab();
    const earlier = textsOf("ada", storage);
    earlier.keep("one", text("garden"));
    earlier.keep("two", text("kitchen"));
    for (const key of ["one", "two"]) earlier.release(key);
    const later = textsOf("ada", storage);
    expect(later.take("garden")).toEqual([["one", text("garden")]]);
    expect(later.take("garden")).toEqual([]);
    expect(later.take("kitchen")).toEqual([["two", text("kitchen")]]);
    later.keep("one");
    later.keep("two");
    expect(storage.items.size).toBe(0);
  });

  it("leaves a nested edit for the page that contains its slot", () => {
    const storage = tab();
    const earlier = textsOf("ada", storage);
    const edit = text("garden");
    const path = [{ template: 1, row: "a4", slot: 2 }];
    const nested = { ...edit, place: { ...edit.place, path } };
    earlier.keep("nested", nested);
    earlier.release("nested");
    const later = textsOf("ada", storage);
    expect(later.take("garden", "b2")).toEqual([]);
    expect(later.take("garden", "a2")).toEqual([["nested", nested]]);
    later.keep("nested");
  });

  it("wakes a replacement that opened while the old page was sending", async () => {
    const storage = tab();
    const earlier = textsOf("ada", storage);
    earlier.keep("leaving", text("garden"));
    const later = textsOf("ada", storage);
    expect(later.take("garden")).toEqual([]);
    const received: string[] = [];
    const stop = later.onRelease!(() => {
      for (const [key] of later.take("garden")) received.push(key);
    });
    earlier.release("leaving");
    await Promise.resolve();
    stop();
    expect(received).toEqual(["leaving"]);
    later.keep("leaving");
  });

  it("gives no page a text that another page is sending", () => {
    const storage = tab();
    const texts = textsOf("ada", storage);
    texts.keep("one", text("garden"));
    expect(textsOf("ada", storage).take("garden")).toEqual([]);
    texts.keep("one");
  });

  it("gives another person and another deployment nothing", () => {
    const storage = tab();
    const texts = textsOf("ada", storage);
    texts.keep("one", text("garden"));
    texts.release("one");
    const ben = textsOf("ben", storage);
    const other = textsOf("ada", storage, "other");
    for (const others of [ben, other]) {
      expect(others.take("garden")).toEqual([]);
      expect(others.waiting).toBe(false);
    }
    expect(texts.waiting).toBe(true);
    // Another person's page leaves the text to the one who typed it.
    ben.keep("two", text("garden"));
    ben.keep("two");
    expect(textsOf("ada", storage).take("garden").length).toBe(1);
    texts.keep("one");
  });

  it("removes a text that nobody has asked for in a week", () => {
    const storage = tab();
    const texts = textsOf("ada", storage);
    texts.keep("one", text("garden"));
    texts.release("one");
    storage.now += 7 * day - 1;
    expect(texts.take("garden").length).toBe(1);
    texts.release("one");
    storage.now++;
    expect(texts.take("garden")).toEqual([]);
    // The next page of any person clears the storage.
    expect(textsOf("ben", storage)).toBeDefined();
    expect(storage.items.size).toBe(0);
  });

  it("works without recovery when the tab denies storage", () => {
    const storage = tab();
    storage.getItem = () => {
      throw new Error("storage unavailable");
    };
    expect(unsavedTexts("server", "ada", storage)).toBeUndefined();
  });

  it("leaves an unreadable version out of the next page", () => {
    const storage = tab();
    const earlier = textsOf("ada", storage);
    earlier.keep("broken", text("garden"));
    earlier.release("broken");
    for (const [name, value] of storage.items) {
      storage.setItem(name, value.replace(String(2n ** 60n), "unknown"));
    }
    expect(textsOf("ada", storage).take("garden")).toEqual([]);
  });

  it("does not restore a superseded edit when its replacement is too long", () => {
    const storage = tab();
    const earlier = textsOf("ada", storage);
    earlier.keep("replaced", text("garden"));
    expect(earlier.keep("replaced", text("garden", "x".repeat(2 ** 20)))).toBe(
      false,
    );
    earlier.release("replaced");
    expect(textsOf("ada", storage).take("garden")).toEqual([]);
  });

  it("starts without texts when something else wrote the item", () => {
    for (const written of ["null", "5", "[null]", '{"one":{}}', "{"]) {
      const storage = tab();
      storage.setItem("cf.row.unsaved.1", written);
      const texts = textsOf("ada", storage);
      expect(texts.waiting).toBe(false);
      expect(texts.keep("one", text("garden"))).toBe(true);
      texts.keep("one");
      expect(storage.items.size).toBe(0);
    }
  });

  it("says when the tab has no room, and keeps what it has", () => {
    const storage = tab();
    const texts = textsOf("ada", storage);
    expect(texts.keep("one", text("garden"))).toBe(true);
    expect(texts.keep("two", text("garden", "x".repeat(2 ** 20)))).toBe(false);
    storage.setItem = () => {
      throw new DOMException("Full", "QuotaExceededError");
    };
    expect(texts.keep("two", text("garden"))).toBe(false);
    for (const key of ["one", "two"]) texts.release(key);
    expect(textsOf("ada", storage).take("garden").length).toBe(1);
    texts.keep("one");
  });

  it("keeps nothing where the browser denies the page its storage", () => {
    const original = Object.getOwnPropertyDescriptor(
      globalThis,
      "sessionStorage",
    )!;
    Object.defineProperty(globalThis, "sessionStorage", {
      configurable: true,
      get() {
        throw new DOMException("Access is denied", "SecurityError");
      },
    });
    try {
      expect(unsavedTexts("server", "ada")).toBeUndefined();
    } finally {
      Object.defineProperty(globalThis, "sessionStorage", original);
    }
  });
});
