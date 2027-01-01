import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { holdNavigation } from "../src/row/hold-navigation.ts";

const origin = "https://shell.test";

/** A page with typed text, whose browser tells it before it leaves. */
class FakePage extends EventTarget {
  readonly navigation = new EventTarget();

  /** Where the browser went, and whether it asked the person before. */
  readonly left: { url: string; asked: boolean }[] = [];
  readonly saved = Promise.withResolvers<void>();

  /** Whether an answer for the text can still come. */
  waits = true;

  /** Whether the tab has room for the text. */
  room = true;

  /** Whether the editors leave the text to the next page. */
  handsOver = false;

  /** Whether the server has yet to get the text, so that an editor asks. */
  editorAsks = true;

  /** Whether another part of the page asks the person to stay. */
  eventsWait = false;

  /** Whether the tab has text of an earlier page. */
  unsent = false;

  /** Whether the current page has a sent edit that awaits its answer. */
  sent = false;

  notices = 0;

  /** How often the page said that it stays, because a text was not saved. */
  stays = 0;
  readonly location = {
    origin,
    assign: (url: string) => this.go(url),
    replace: (url: string) => this.go(url, { navigationType: "replace" }),
    reload: () => this.go(origin + "/note", { navigationType: "reload" }),
  };
  readonly stop = holdNavigation(
    {
      saved: () => this.waits ? this.saved.promise : undefined,
      keep: (leaving) => {
        this.unsent ||= this.sent && this.room;
        this.handsOver = leaving && this.room;
        return this.room;
      },
      unsent: () => this.unsent,
      waiting: () => {
        this.notices++;
        return () => this.notices--;
      },
      stays: () => this.stays++,
    },
    this as unknown as typeof globalThis,
  );

  /** Follows a link, as a browser does. */
  go(url: string, fields: object = {}) {
    const event = Object.assign(new Event("navigate", { cancelable: true }), {
      destination: { url, sameDocument: false },
      navigationType: "push",
      downloadRequest: null,
      ...fields,
    });
    if (!this.navigation.dispatchEvent(event)) return;
    // The page registers its questions after the shell has started.
    const ask = (event: Event) => {
      const editor = this.editorAsks && !this.handsOver;
      if (this.eventsWait || editor) event.preventDefault();
    };
    this.addEventListener("beforeunload", ask);
    const asked = this.close();
    this.removeEventListener("beforeunload", ask);
    this.left.push({ url, asked });
  }

  /** Closes the tab. Returns whether the browser asks the person before. */
  close(): boolean {
    return !this.dispatchEvent(
      new Event("beforeunload", { cancelable: true }),
    );
  }
}

describe("holdNavigation", () => {
  it("asks before closing a tab with an edit first kept at unload", () => {
    const page = new FakePage();
    page.sent = true;
    page.editorAsks = false;
    expect(page.close()).toBe(true);
    page.stop();
  });

  it("leaves once the text is saved", async () => {
    using time = new FakeTime();
    const page = new FakePage();
    page.go(origin + "/members");
    await time.tickAsync(1_000);
    expect(page.left).toEqual([]);
    expect(page.notices).toBe(1);
    page.saved.resolve();
    await time.tickAsync(0);
    expect(page.left).toEqual([{ url: origin + "/members", asked: false }]);
    expect(page.notices).toBe(0);
    page.stop();
  });

  it("leaves after five seconds without an answer", async () => {
    using time = new FakeTime();
    const page = new FakePage();
    page.go(origin + "/note", { navigationType: "reload" });
    await time.tickAsync(4_999);
    expect(page.left).toEqual([]);
    await time.tickAsync(1);
    expect(page.left).toEqual([{ url: origin + "/note", asked: false }]);
    page.stop();
  });

  it("leaves at once when the person presses again", async () => {
    using time = new FakeTime();
    const page = new FakePage();
    page.go(origin + "/members");
    page.go(origin + "/history");
    const left = [{ url: origin + "/history", asked: false }];
    expect(page.left).toEqual(left);
    page.saved.resolve();
    await time.tickAsync(10_000);
    expect(page.left).toEqual(left);
    expect(page.notices).toBe(0);
    page.stop();
  });

  it("stays when a text was not saved, until the person asks again", async () => {
    using time = new FakeTime();
    const page = new FakePage();
    page.go(origin + "/members");
    await time.tickAsync(1_000);
    page.saved.reject(new Error("Not saved"));
    await time.tickAsync(10_000);
    expect(page.left).toEqual([]);
    expect([page.notices, page.stays]).toEqual([0, 1]);
    page.waits = false;
    page.go(origin + "/members");
    expect(page.left).toEqual([{ url: origin + "/members", asked: false }]);
    page.stop();
  });

  it("asks only when the next page cannot send the text", () => {
    const page = new FakePage();
    page.waits = false;
    page.go(origin + "/members");
    page.go("https://other.test/");
    page.room = false;
    page.go(origin + "/members");
    expect(page.left.map((l) => l.asked)).toEqual([false, true, true]);
    page.stop();
  });

  it("asks for a text on its way that the tab has no room for", () => {
    const page = new FakePage();
    page.waits = false;
    page.editorAsks = false;
    page.go(origin + "/members");
    page.room = false;
    page.go(origin + "/members");
    expect(page.left.map((l) => l.asked)).toEqual([false, true]);
    expect(page.close()).toBe(true);
    page.stop();
  });

  it("lets the page ask for another reason", () => {
    const page = new FakePage();
    page.waits = false;
    page.eventsWait = true;
    page.go(origin + "/members");
    expect(page.left.at(-1)?.asked).toBe(true);
    page.stop();
  });

  it("asks for the text again after the person stayed", () => {
    const page = new FakePage();
    page.waits = false;
    page.go(origin + "/members");
    expect(page.handsOver).toBe(true);
    page.close();
    expect(page.handsOver).toBe(false);
    page.stop();
  });

  it("asks before the tab closes with text of an earlier page", () => {
    const page = new FakePage();
    expect(page.close()).toBe(false);
    page.unsent = true;
    expect(page.close()).toBe(true);
    page.waits = false;
    page.go(origin + "/members");
    expect(page.left.at(-1)?.asked).toBe(false);
    page.stop();
  });

  it("cancels a held destination for a download or a change inside the page", async () => {
    using time = new FakeTime();
    for (
      const fields of [
        { downloadRequest: "" },
        { destination: { url: origin + "/note#a", sameDocument: true } },
      ]
    ) {
      const page = new FakePage();
      page.go(origin + "/members");
      await time.tickAsync(500);
      page.go(origin + "/note", fields);
      page.saved.resolve();
      await time.tickAsync(6000);
      expect(page.left.map((item) => item.url)).toEqual([origin + "/note"]);
      expect(page.notices).toBe(0);
      page.stop();
    }
  });

  it("holds no download and no change inside the page", () => {
    const page = new FakePage();
    for (
      const fields of [
        { downloadRequest: "" },
        { destination: { url: origin + "/note#a", sameDocument: true } },
      ]
    ) page.go(origin + "/file", fields);
    expect(page.left.length).toBe(2);
    page.stop();
    page.go(origin + "/members");
    expect(page.left.length).toBe(3);
  });
});
