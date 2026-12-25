import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { Backoff } from "../src/row/backoff.ts";

describe("Backoff", () => {
  it("waits longer before each attempt of a series and starts over later", () => {
    let now = 0;
    const backoff = new Backoff(() => now);
    const attempt = () => {
      const delay = backoff.next();
      now += delay;
      return delay;
    };
    expect(Array.from({ length: 8 }, attempt)).toEqual(
      [0, 250, 500, 1000, 2000, 4000, 8000, 10_000],
    );
    // A connection that closes soon continues the series.
    now += 5000;
    expect(attempt()).toBe(10_000);
    now += 30_000;
    expect(attempt()).toBe(0);
  });

  it("goes on with a series of connections that opened nothing, however long each lasted", () => {
    let now = 0;
    const backoff = new Backoff(() => now);
    const delays = [];
    for (const opened of [false, false, false, true, false]) {
      const delay = backoff.next(opened);
      delays.push(delay);
      now += delay + 60_000;
    }
    expect(delays).toEqual([0, 250, 500, 0, 250]);
  });

  it("waits for the longest time that the ending sessions name", () => {
    const backoff = new Backoff(() => 0);
    backoff.postpone(3000);
    backoff.postpone(700);
    backoff.postpone();
    expect(backoff.next()).toBe(3000);
  });

  it("waits once for at least as long as the server asks", () => {
    let now = 0;
    const backoff = new Backoff(() => now);
    const attempt = (least?: number) => {
      backoff.postpone(least);
      const delay = backoff.next();
      now += delay;
      return delay;
    };
    expect([attempt(40_000), attempt(), attempt(100), attempt()])
      .toEqual([40_000, 250, 500, 1000]);
  });
});
