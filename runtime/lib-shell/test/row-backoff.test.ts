import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  Backoff,
  ServerUnavailable,
  whenAvailable,
} from "../src/row/backoff.ts";

describe("Backoff", () => {
  it("waits longer before each attempt of a series and starts over later", () => {
    let now = 0;
    const backoff = new Backoff(() => now, () => 0);
    const attempt = () => {
      const delay = backoff.next();
      now += delay;
      return delay;
    };
    expect(Array.from({ length: 7 }, attempt)).toEqual(
      [250, 500, 1000, 2000, 4000, 8000, 10_000],
    );
    // A connection that closes soon continues the series.
    now += 5000;
    expect(attempt()).toBe(10_000);
    now += 30_000;
    expect(attempt()).toBe(10_000);
    now += 30_001;
    expect(attempt()).toBe(250);
  });

  it("goes on with a series of connections that opened nothing, however long each lasted", () => {
    let now = 0;
    const backoff = new Backoff(() => now, () => 0);
    const delays = [];
    for (const opened of [false, false, false, true, false]) {
      const delay = backoff.next(opened);
      delays.push(delay);
      now += delay + 60_000;
    }
    expect(delays).toEqual([250, 500, 1000, 250, 500]);
  });

  it("waits for the longest time that the ending sessions name", () => {
    const backoff = new Backoff(() => 0, () => 0);
    backoff.postpone(3000);
    backoff.postpone(700);
    backoff.postpone();
    expect(backoff.next()).toBe(3000);
  });

  it("waits once for at least as long as the server asks", () => {
    let now = 0;
    const backoff = new Backoff(() => now, () => 0);
    const attempt = (least?: number) => {
      backoff.postpone(least);
      const delay = backoff.next();
      now += delay;
      return delay;
    };
    expect([attempt(40_000), attempt(), attempt(100), attempt()])
      .toEqual([40_000, 500, 1000, 2000]);
  });

  it("stays within the longest delay of a timer", () => {
    for (const least of [2 ** 31 - 1, 3_000_000_000, 2 ** 32 - 1]) {
      const backoff = new Backoff(() => 0, () => 0.5);
      backoff.postpone(least);
      expect(backoff.next()).toBe(2 ** 31 - 1);
    }
  });

  it("adds up to the length of an interval at random, and at most a minute (T-CONN-18)", () => {
    for (
      const [least, random, wait] of [
        [1000, 0, 1000],
        [1000, 0.5, 1500],
        [1000, 0.999, 1999],
        [600_000, 0.5, 630_000],
      ]
    ) {
      const backoff = new Backoff(() => 0, () => random);
      backoff.postpone(least);
      expect(backoff.next()).toBe(wait);
    }
  });
});

describe("whenAvailable()", () => {
  it("opens again while the server is unavailable (CONN-11)", async () => {
    const refusals = [0, undefined];
    let waits = 0;
    const opened = await whenAvailable(
      () =>
        refusals.length
          ? Promise.reject(new ServerUnavailable(refusals.shift()))
          : Promise.resolve("open"),
      undefined,
      () => {
        waits++;
        return Promise.resolve();
      },
    );
    expect(opened).toBe("open");
    expect(waits).toBe(2);
  });

  it("does not try again after another failure, or when it is not wanted", async () => {
    for (
      const [error, wanted] of [
        [new Error("Refused"), true],
        [new ServerUnavailable(0), false],
      ] as const
    ) {
      let attempts = 0;
      const opening = whenAvailable(() => {
        attempts++;
        return Promise.reject(error);
      }, () => wanted);
      await expect(opening).rejects.toBe(error);
      expect(attempts).toBe(1);
    }
  });

  it("stops when it is no longer wanted after a wait", async () => {
    let wanted = true;
    let attempts = 0;
    const opening = whenAvailable(
      () => {
        attempts++;
        return Promise.reject(new ServerUnavailable());
      },
      () => wanted,
      () => {
        wanted = false;
        return Promise.resolve();
      },
    );
    await expect(opening).rejects.toThrow("Server unavailable");
    expect(attempts).toBe(1);
  });
});
