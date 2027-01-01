import { expect } from "@std/expect";

import { DeviceIdentity, type RowSession } from "@commonfabric/lib-shell/row";
import type { EndSession } from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { SigningKey } from "../../client/src/identity/mod.ts";
import {
  ServedPage,
  turns,
} from "../../lib-shell/test/mounted-view.fixture.ts";
import { startRowShell } from "../src/row/entry.ts";
import { installGlobals } from "./browser-globals.ts";

/** The server cannot read a message, which ends the page's session. */
const unreadable: EndSession = { kind: "closing", reason: "protocol" };

/** What the page says when that happens. */
const notice = "Session ended (protocol).";

/** A `Storage` over a map. */
function storage() {
  const values = new Map<string, string>();
  return {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
    removeItem: (key: string) => values.delete(key),
  };
}

/** Closes the page, as when the person leaves it. */
function leave() {
  globalThis.dispatchEvent(new Event("pagehide"));
}

/** Runs `test` with the page of a signed-in person on the screen. */
async function withPage(
  test: (page: ServedPage, session: RowSession) => Promise<void>,
  prepare = (_page: ServedPage) => {},
) {
  const person = new SigningKey();
  using page = new ServedPage(person);
  const url = "https://server.invalid/" + person.did;
  let state: unknown = null;
  const restore = installGlobals({
    // A page in a frame draws the pattern without the person's own controls.
    self: {},
    top: {},
    location: new URL(url),
    history: {
      get state() {
        return state;
      },
      replaceState: (next: unknown) => state = next,
    },
    localStorage: storage(),
    sessionStorage: storage(),
    IntersectionObserver: class {
      observe() {}
      disconnect() {}
    },
    WebSocket: page.WebSocket,
    navigation: new EventTarget(),
  });
  try {
    await DeviceIdentity.link(
      localStorage,
      () => Promise.resolve(person),
      page.identity,
      BigInt(Date.now() + 86_400_000),
      () => Promise.resolve(),
    );
    prepare(page);
    const session = await startRowShell(
      url,
      page.assets,
      { kind: "absent" },
      page.description,
    );
    await turns();
    if (!session || !page.drawn) throw new Error("The page did not open");
    await test(page, session);
  } finally {
    leave();
    await turns();
    restore();
  }
}

/** Follows a link to another page. Returns whether the browser goes there. */
function follow() {
  return navigation.dispatchEvent(
    Object.assign(new Event("navigate", { cancelable: true }), {
      destination: { url: "https://server.invalid/next", sameDocument: false },
      navigationType: "push",
      downloadRequest: null,
    }),
  );
}

/** Closes the page. Returns whether the browser asks the person before. */
function close() {
  return !globalThis.dispatchEvent(
    new Event("beforeunload", { cancelable: true }),
  );
}

describe("A page with typed text", () => {
  /** Leaves text in the tab, which the page then sends. */
  const typed = (page: ServedPage) => page.keepText("Water the basil");

  it("says that it waits for the server, and why it stays after a refusal", async () => {
    await withPage(async (page) => {
      await page.received.promise;
      expect(follow()).toBe(false);
      expect(page.text).not.toContain("Saving what you typed…");
      // The page says that it waits after 300 ms.
      await new Promise((next) => setTimeout(next, 350));
      expect(page.text).toContain("Saving what you typed…");

      page.refuse();
      await turns();
      expect(page.text).toContain("Water the basil");
      expect(page.text).toContain("Some of what you typed was not saved.");
      expect(page.text).not.toContain("Saving what you typed…");
    }, typed);
  });

  it("goes at the second request and leaves the text in the tab", async () => {
    await withPage(async (page) => {
      await page.received.promise;
      expect(follow()).toBe(false);
      expect(follow()).toBe(true);
      expect(close()).toBe(false);
      expect(sessionStorage.getItem("cf.row.unsaved.1"))
        .toContain("Water the basil");
    }, typed);
  });

  it("asks before the tab closes, which would end the text", async () => {
    await withPage(async (page) => {
      await page.received.promise;
      expect(close()).toBe(true);
    }, typed);
  });

  it("goes at once when the server has the text", async () => {
    await withPage(async (page) => {
      await page.received.promise;
      await turns();
      expect(follow()).toBe(true);
      expect(close()).toBe(false);
      expect(sessionStorage.getItem("cf.row.unsaved.1")).toBe(null);
    }, (page) => {
      page.confirms = true;
      typed(page);
    });
  });
});

describe("The end of a page's session", () => {
  it("keeps a press that the worker still had (CONN-21)", async () => {
    await withPage(async (page, session) => {
      page.worker.hold();
      page.press();
      await page.worker.busy.promise;
      page.end(unreadable);
      await turns();
      expect(page.text).not.toContain(notice);
      expect(session.pending).toEqual([]);

      page.worker.release();
      await turns();
      expect(page.text).toContain(notice);
      expect(page.drawn).toBe(false);
      // `Reconnect` saves these for the next page.
      expect(session.pending.map((action) => action.clientEventId))
        .toEqual(["1".padStart(32, "0")]);
      expect(page.events).toEqual([]);
    });
  });

  it("does not keep a press that the server confirmed", async () => {
    await withPage(async (page, session) => {
      page.confirms = true;
      page.press();
      await page.received.promise;
      await turns();
      page.end(unreadable);
      await turns();
      expect(page.text).toContain(notice);
      expect(page.events).toHaveLength(1);
      expect(session.pending).toEqual([]);
    });
  });

  it("says nothing when the person leaves the page meanwhile", async () => {
    await withPage(async (page) => {
      page.worker.hold();
      page.press();
      await page.worker.busy.promise;
      page.end(unreadable);
      await turns();
      leave();
      await turns();
      expect(page.text).not.toContain(notice);
    });
  });
});
