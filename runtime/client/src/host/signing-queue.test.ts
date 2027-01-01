import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  bindSigningQueue,
  closeInOrder,
  SigningQueue,
} from "./signing-queue.ts";

describe("signing-queue", () => {
  it("sends within the call for a key that signs at once", () => {
    const queue = new SigningQueue();
    const sent: number[] = [];
    for (let i = 0; i < 2; i++) {
      queue.next(
        (sequence) => Uint8Array.of(Number(sequence)),
        ([sequence]) => sent.push(sequence),
      );
    }
    expect(sent).toEqual([1, 2]);
  });

  it("keeps the order of messages whose signatures take different times", async () => {
    const queue = new SigningQueue();
    const sent: (number | string)[] = [];
    const slow = Promise.withResolvers<Uint8Array<ArrayBuffer>>();
    const first = queue.next(
      () => slow.promise,
      ([value]) => sent.push(value),
    );
    const second = queue.next(
      (sequence) => Promise.resolve(Uint8Array.of(Number(sequence))),
      ([value]) => sent.push(value),
    );
    const last = queue.run(() => sent.push("close"));
    expect(sent).toEqual([]);

    slow.resolve(Uint8Array.of(1));
    await Promise.all([first, second, last]);

    expect(sent).toEqual([1, 2, "close"]);
  });

  it("sends later messages after a signature that fails", async () => {
    const queue = new SigningQueue();
    const failed = queue.next(
      () => Promise.reject(new Error("No signature")),
      () => "sent",
    );
    const later = queue.next(
      (sequence) => Uint8Array.of(Number(sequence)),
      ([sequence]) => sequence,
    );

    await expect(failed).rejects.toThrow("No signature");

    expect(await later).toBe(2);
  });

  it("runs at once again after its messages are sent", async () => {
    const queue = new SigningQueue();
    await queue.next(() => Promise.resolve(new Uint8Array()), () => {});
    await Promise.resolve();
    expect(queue.run(() => "now")).toBe("now");
  });

  describe("closeInOrder()", () => {
    /** A socket that records what a session does to it. */
    function socket() {
      const calls: string[] = [];
      return {
        calls,
        socket: {
          send: () => calls.push("send"),
          close: () => calls.push("close"),
        } as unknown as WebSocket,
      };
    }

    it("closes a socket after the message its session is still signing", async () => {
      const { calls, socket: closing } = socket();
      const queue = new SigningQueue();
      bindSigningQueue(closing, queue);
      const signed = Promise.withResolvers<Uint8Array<ArrayBuffer>>();
      queue.next(() => signed.promise, (bytes) => closing.send(bytes));

      closeInOrder(closing);
      expect(calls).toEqual([]);

      signed.resolve(new Uint8Array());
      await queue.pending;
      expect(calls).toEqual(["send", "close"]);
    });

    it("closes at once a socket on which no session signs", () => {
      const { calls, socket: closing } = socket();
      closeInOrder(closing);
      expect(calls).toEqual(["close"]);
    });
  });
});
