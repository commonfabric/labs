import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { chunk, Watcher, watcherCounts } from "./bench-watchers.ts";

describe("bench-watchers", () => {
  describe("chunk()", () => {
    it("keeps every element in order, with a shorter last part", () => {
      expect(chunk([1, 2, 3, 4, 5], 2)).toEqual([[1, 2], [3, 4], [5]]);
    });

    it("returns no part of an empty list", () => {
      expect(chunk([], 2)).toEqual([]);
    });
  });

  describe("Watcher", () => {
    describe("receive()", () => {
      it("throws when the connection was lost before the call", async () => {
        const socket = { onclose: () => {}, close() {} };
        using watcher = new Watcher(socket as unknown as WebSocket);
        socket.onclose();
        await expect(watcher.receive()).rejects.toThrow("disconnected");
      });
    });
  });

  describe("watcherCounts", () => {
    it("leaves room in a space for the page of the person who edits", () => {
      for (const count of watcherCounts) expect(count).toBeLessThan(64);
    });
  });
});
