import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { describe, it } from "@commonfabric/test-support/test";

import { untilSaved } from "../src/row/leaving.ts";

/** Starts to wait for the text of the view `name`, and records the end. */
function leave(name: string, ended: string[]) {
  const { promise, resolve } = Promise.withResolvers<void>();
  untilSaved(promise).then(() => ended.push(name));
  return resolve;
}

describe("untilSaved", () => {
  it("ends when the text is saved, and after ten seconds", async () => {
    using time = new FakeTime();
    const ended: string[] = [];
    const saved = leave("saved", ended);
    leave("silent", ended);
    saved();
    await time.tickAsync(9_999);
    expect(ended).toEqual(["saved"]);
    await time.tickAsync(1);
    expect(ended).toEqual(["saved", "silent"]);
  });

  it("keeps four views open and ends the oldest for a fifth", async () => {
    using time = new FakeTime();
    const ended: string[] = [];
    for (const name of ["a", "b", "c", "d"]) leave(name, ended);
    await time.tickAsync(0);
    expect(ended).toEqual([]);
    leave("e", ended);
    leave("f", ended);
    await time.tickAsync(0);
    expect(ended).toEqual(["a", "b"]);
    await time.tickAsync(10_000);
    expect(ended.length).toBe(6);
  });
});
