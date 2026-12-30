import { expect } from "@std/expect";
import type { Page } from "playwright-core";

import { describe, it } from "@commonfabric/test-support/test";

import { messageText, sizes, Tab } from "./bench-apps.ts";

type Frame = (frame: { payload: string }) => void;

/** A page whose sockets a test opens, and which draws its target at 5 ms. */
class FakePage {
  #opened?: (socket: unknown) => void;

  on(_event: "websocket", opened: (socket: unknown) => void) {
    this.#opened = opened;
  }

  evaluate() {
    return Promise.resolve(5);
  }

  /** Opens a socket and returns what receives a message of `bytes` on it. */
  open() {
    let received: Frame;
    this.#opened!({
      on(event: string, listener: Frame) {
        if (event === "framereceived") received = listener;
      },
    });
    return (bytes: number) => received({ payload: "x".repeat(bytes) });
  }
}

describe("bench-apps", () => {
  describe("Tab", () => {
    describe("navigate()", () => {
      it("counts what arrives after the draw, and leaves it out of the time", async () => {
        const page = new FakePage();
        const tab = new Tab(page as unknown as Page);
        const timed = await tab.navigate(() => {
          const receive = page.open();
          receive(100);
          setTimeout(() => receive(20), 300);
          // Over half a second after the draw, but not after the last message.
          // The wait that the last message starts is due later than this timer,
          // so a slow machine does not change the order.
          setTimeout(() => receive(3), 600);
          return Promise.resolve();
        });
        expect(timed).toEqual({ ms: 5, bytes: 123 });
      });

      it("does not count the socket of the page before", async () => {
        const page = new FakePage();
        const tab = new Tab(page as unknown as Page);
        const before = page.open();
        before(1000);
        const { bytes } = await tab.navigate(() => {
          before(500);
          page.open()(100);
          return Promise.resolve();
        });
        expect(bytes).toBe(100);
        expect(tab.bytes).toBe(1600);
      });
    });
  });

  describe("messageText()", () => {
    const texts = Array.from(
      { length: sizes.messages },
      (_, i) => messageText(i + 1),
    );

    it("returns the same text for the same number", () => {
      expect(messageText(5)).toBe(texts[4]);
    });

    it("returns no text that is part of another one", () => {
      // A page is ready once it shows a text, so another must not match it.
      const last = texts[texts.length - 1];
      expect(texts.filter((text) => text.includes(last))).toEqual([last]);
      expect(new Set(texts).size).toBe(texts.length);
    });

    it("returns a long text for every twelfth number", () => {
      const long = texts.filter((text) => text.split(" ").length > 30);
      expect(long).toHaveLength(Math.floor(sizes.messages / 12));
    });
  });
});
