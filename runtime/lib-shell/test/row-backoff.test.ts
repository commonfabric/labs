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
});
