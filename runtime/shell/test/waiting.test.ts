/** The notice for changes that wait for a space, without a browser. */

import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import {
  DirectoryBusy,
  type RowDriver,
  type WaitingActions,
} from "@commonfabric/lib-shell/row";
import { describe, it } from "@commonfabric/test-support/test";

import { resolveOpening } from "../src/row/panels.ts";
import {
  askBeforeLeaving,
  findObstacle,
  type Obstacle,
  showWaiting,
} from "../src/row/waiting.ts";
import { installGlobals } from "./browser-globals.ts";

type Resolved = Awaited<ReturnType<RowDriver["resolve"]>>;

/** An element that records its text, children and click handler. */
class FakeElement {
  children: FakeElement[] = [];
  parent?: FakeElement;
  disabled = false;
  textContent = "";
  onclick?: (event: { isTrusted: boolean }) => Promise<void>;

  constructor(readonly tag: string) {}

  get isConnected(): boolean {
    return this.tag === "body" || !!this.parent?.isConnected;
  }

  append(...children: FakeElement[]) {
    for (const child of children) {
      child.remove();
      child.parent = this;
      this.children.push(child);
    }
  }

  remove() {
    const siblings = this.parent?.children;
    siblings?.splice(siblings.indexOf(this), 1);
    this.parent = undefined;
  }

  setAttribute() {}

  /** The texts below this element, in order, without the empty ones. */
  get lines(): string[] {
    return [this.textContent, ...this.children.flatMap((c) => c.lines)]
      .filter((text) => text !== "");
  }

  get button(): FakeElement | undefined {
    return this.tag === "button"
      ? this
      : this.children.map((child) => child.button).find((found) => found);
  }
}

/** A page with a session whose changes the test decides. */
function fixture(obstacle: (space: string) => Obstacle | undefined) {
  const time = new FakeTime(0);
  const body = new FakeElement("body");
  const restore = installGlobals({
    document: { createElement: (tag: string) => new FakeElement(tag) },
  });
  const failures: unknown[] = [];
  const discarded: string[] = [];
  const questions: string[] = [];
  let waiting: WaitingActions[] = [];
  let changed = () => {};
  const stop = showWaiting(
    {
      get waiting() {
        return waiting;
      },
      watch(listener) {
        changed = listener;
        return () => {
          changed = () => {};
        };
      },
      discard(id) {
        discarded.push(id);
        const found = waiting.find(({ first }) => first.clientEventId === id);
        waiting = waiting.filter((item) => item !== found);
        return found?.count ?? 0;
      },
    },
    (space) => {
      questions.push(space);
      return Promise.resolve(obstacle(space));
    },
    () => body as unknown as Element,
    (error) => failures.push(error),
  );
  return {
    time,
    body,
    failures,
    discarded,
    questions,
    stop,
    /** Replaces the changes that wait, as `[space, first, count, since]`. */
    async wait(...items: [string, string, number, number][]) {
      waiting = items.map(([space, clientEventId, count, since]) => ({
        space,
        count,
        since,
        first: { clientEventId, space, instance: "", label: "Edit" },
      }));
      changed();
      await time.runMicrotasks();
    },
    [Symbol.dispose]() {
      stop();
      restore();
      time.restore();
    },
  };
}

const home = { space: "home", name: "Your Home", closed: true };

describe("showWaiting()", () => {
  it("names the closed space and the number of changes after ten seconds", async () => {
    using page = fixture(() => home);
    await page.wait(["a", "1", 2, 0], ["b", "2", 1, 500]);
    await page.time.tickAsync(9_999);
    expect([page.body.lines, page.questions]).toEqual([[], []]);

    await page.time.tickAsync(1);
    await page.time.runMicrotasks();
    expect(page.body.lines).toEqual([
      "Your Home cannot be opened now. 2 changes are not saved yet.",
      "Discard the oldest change",
    ]);
    await page.time.tickAsync(500);
    await page.time.runMicrotasks();
    expect(page.body.lines[0]).toBe(
      "Your Home cannot be opened now. 3 changes are not saved yet.",
    );

    await page.wait(["b", "2", 1, 500]);
    expect(page.body.lines).toEqual([
      "Your Home cannot be opened now. 1 change is not saved yet.",
      "Discard this change",
    ]);
    await page.wait();
    expect(page.body.children).toEqual([]);
    expect(page.failures).toEqual([]);
  });

  it("discards the oldest change on a trusted press and counts those that built on it", async () => {
    using page = fixture(() => home);
    await page.wait(["b", "2", 1, 500], ["a", "1", 3, 0]);
    await page.time.tickAsync(10_500);
    await page.time.runMicrotasks();
    const button = page.body.button!;
    await button.onclick!({ isTrusted: false });
    expect(page.discarded).toEqual([]);
    await button.onclick!({ isTrusted: true });
    await page.time.runMicrotasks();
    expect(page.discarded).toEqual(["1"]);
    expect(page.body.lines).toEqual([
      "Your Home cannot be opened now. 1 change is not saved yet.",
      "Discard this change",
      "3 changes are discarded, because the later ones build on the first.",
    ]);

    await page.wait();
    expect(page.body.lines).toHaveLength(1);
    await page.time.tickAsync(10_000);
    await page.time.runMicrotasks();
    expect(page.body.children).toEqual([]);
  });

  it("has one line for each space and shows nothing without a connection", async () => {
    let connected = true;
    using page = fixture((space) =>
      connected
        ? { space, name: "“" + space + "”", closed: space === "a" }
        : undefined
    );
    await page.wait(["a", "1", 1, 0], ["b", "2", 2, 0]);
    await page.time.tickAsync(10_000);
    await page.time.runMicrotasks();
    expect(page.body.lines).toEqual([
      "“a” cannot be opened now. 1 change is not saved yet.",
      "Discard this change",
      "“b” is busy or waits for another space. 2 changes are not saved yet.",
      "Discard the oldest change",
    ]);
    // Changes that come quickly after another cause no new questions.
    await page.wait(["a", "1", 2, 0], ["b", "2", 2, 0]);
    expect(page.questions).toEqual(["a", "b"]);

    connected = false;
    await page.time.tickAsync(10_000);
    await page.time.runMicrotasks();
    expect(page.body.children).toEqual([]);
  });

  it("keeps two spaces with the same name apart", async () => {
    using page = fixture((space) => ({
      space,
      name: "“Garden”",
      closed: true,
    }));
    await page.wait(["a", "1", 1, 0], ["b", "2", 2, 0]);
    await page.time.tickAsync(10_000);
    await page.time.runMicrotasks();
    expect(page.body.lines).toEqual([
      "“Garden” cannot be opened now. 1 change is not saved yet.",
      "Discard this change",
      "“Garden” cannot be opened now. 2 changes are not saved yet.",
      "Discard the oldest change",
    ]);
  });

  it("removes the notice when the page ends", async () => {
    using page = fixture(() => home);
    await page.wait(["a", "1", 1, 0]);
    await page.time.tickAsync(10_000);
    await page.time.runMicrotasks();
    expect(page.body.children).toHaveLength(1);
    page.stop();
    expect(page.body.children).toEqual([]);
  });
});

describe("askBeforeLeaving()", () => {
  /** A session with one change, which the test sends, answers or replaces. */
  function leaving() {
    const page = new EventTarget();
    const state = {
      waiting: true,
      hasUnsent: true,
      leaving: false,
      received: true,
    };
    const watchers = new Set<() => void>();
    const stop = askBeforeLeaving(
      {
        get waiting() {
          return state.waiting ? [{} as WaitingActions] : [];
        },
        get hasUnsent() {
          return state.hasUnsent;
        },
        get leaving() {
          return state.leaving;
        },
        watch(changed) {
          watchers.add(changed);
          return () => {
            watchers.delete(changed);
          };
        },
      },
      () => state.received,
      page,
    );
    return {
      stop,
      /** Changes the session. Returns whether the browser would ask now. */
      asks(changes: Partial<typeof state> = {}) {
        Object.assign(state, changes);
        for (const changed of watchers) changed();
        return !page.dispatchEvent(
          new Event("beforeunload", { cancelable: true }),
        );
      },
    };
  }

  it("asks while the server does not have a change", () => {
    const { asks } = leaving();
    expect(asks()).toBe(true);
    // On its way over an open connection. The server runs it in any case.
    expect(asks({ hasUnsent: false })).toBe(false);
    // The connection is lost, or something on the page still holds the change.
    expect(asks({ received: false })).toBe(true);
    expect(asks({ waiting: false })).toBe(false);
  });

  it("does not ask once the page is being replaced, and asks until then", () => {
    const { asks } = leaving();
    expect(asks()).toBe(true);
    expect(asks({ leaving: true })).toBe(false);
    expect(asks({ leaving: false })).toBe(true);
  });

  it("stops asking when the page's session ends", () => {
    const { asks, stop } = leaving();
    stop();
    expect(asks()).toBe(false);
  });
});

describe("findObstacle()", () => {
  const find = (space: string, closed: string[]) =>
    findObstacle(space, "home", {
      closed: (did) => Promise.resolve(closed.includes(did)),
      name: (did) => Promise.resolve("The " + did),
      shortName: (did) => "Space " + did,
    });

  it("names a closed Home before the space of the change", async () => {
    expect(await find("shop", ["home", "shop"])).toEqual(home);
    expect(await find("home", ["home"])).toEqual(home);
    expect(await find("home", [])).toEqual({ ...home, closed: false });
  });

  it("does not wait long for the list of names", async () => {
    using time = new FakeTime();
    let found: Obstacle | undefined;
    findObstacle("shop", "home", {
      closed: () => Promise.resolve(false),
      name: () => new Promise(() => {}),
      shortName: (did) => "Space " + did,
    }).then((obstacle) => found = obstacle);
    await time.runMicrotasks();
    await time.tickAsync(1_000);
    await time.runMicrotasks();
    expect(found).toEqual({
      space: "shop",
      name: "“Space shop”",
      closed: false,
    });
  });

  it("names the space of the change while Home is open", async () => {
    expect(await find("shop", ["shop"])).toEqual({
      space: "shop",
      name: "“The shop”",
      closed: true,
    });
    expect(await find("shop", [])).toEqual({
      space: "shop",
      name: "“The shop”",
      closed: false,
    });
  });
});

describe("resolveOpening()", () => {
  const notFound: Resolved = { kind: "notFound" };

  /** Starts to resolve an address that the space answers with `answer()`. */
  function opening(answer: () => Resolved) {
    const time = new FakeTime(0);
    const restore = installGlobals({
      document: { createElement: (tag: string) => new FakeElement(tag) },
    });
    const body = new FakeElement("body");
    const panel = new FakeElement("main");
    body.append(panel);
    let waits = 0;
    const stop = new AbortController();
    /** Lets the timers run that start only after an earlier one has ended. */
    const pass = async (ms: number) => {
      for (let left = ms; left > 0; left -= 250) await time.tickAsync(250);
    };
    const resolved = resolveOpening(
      panel as unknown as HTMLElement,
      {
        resolve: async () => {
          await Promise.resolve();
          return answer();
        },
      },
      "cf://host/space/~root",
      () => waits++,
      undefined,
      stop.signal,
    );
    resolved.catch(() => {});
    return {
      pass,
      panel,
      resolved,
      stop,
      get waits() {
        return waits;
      },
      [Symbol.dispose]() {
        restore();
        time.restore();
      },
    };
  }

  it("says after ten seconds that the space is closed, and opens it later", async () => {
    let answer = (): Resolved => ({ kind: "unavailable", retryAfterMs: 250 });
    using page = opening(() => answer());
    await page.pass(7_000);
    expect(page.panel.lines).toEqual([]);
    await page.pass(3_000);
    expect(page.panel.lines).toEqual([
      "This page is not available right now",
      "The server cannot open its space. The page opens when it can.",
    ]);
    // The server can have too little capacity for a while.
    answer = () => {
      throw new DirectoryBusy();
    };
    await page.pass(60_000);
    expect([page.panel.lines.length, page.waits]).toEqual([2, 1]);

    answer = () => notFound;
    await page.pass(2_000);
    expect(await page.resolved).toBe(notFound);
    expect(page.panel.children).toEqual([]);
  });

  it("stops when the page has gone", async () => {
    using gone = opening(() => ({ kind: "unavailable", retryAfterMs: 250 }));
    gone.panel.remove();
    await gone.pass(10_000);
    await expect(gone.resolved).rejects.toThrow("Server unavailable");
    expect(gone.waits).toBe(0);
  });

  it("stops when the page shows something else", async () => {
    using other = opening(() => ({ kind: "unavailable", retryAfterMs: 250 }));
    await other.pass(1_000);
    other.stop.abort();
    await other.pass(10_000);
    await expect(other.resolved).rejects.toThrow("Server unavailable");
    expect([other.waits, other.panel.lines]).toEqual([0, []]);
  });

  it("reports a failure that is no delay at once", async () => {
    using failed = opening(() => {
      throw new Error("Connection closed");
    });
    await failed.pass(250);
    await expect(failed.resolved).rejects.toThrow("Connection closed");
  });
});
